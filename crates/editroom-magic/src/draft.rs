//! The hidden working copy of the project (`MCPDraft` in the original) and
//! applying edits to a `Project`:
//!
//! - [`apply_edit`] applies one [`MagicEdit`] to a [`Project`] — through
//!   `editroom-project`'s public editing API where it has one (`Project::split`,
//!   `Project::delete`, `Project::add_marker`, tracks, …) and directly on the
//!   public `Clip` fields and their verbatim `other` map (grade, transition,
//!   text, transform, ramp) where it does not.
//! - [`MagicDraft`] is the hidden copy an agent edits: `apply`, `undo`,
//!   `redo`, and a fresh `Project` snapshot after every call.
//! - [`plan_from_edits`] turns a list of edits into a [`MagicPlan`] with the
//!   dependency graph the original `MCPDraft.plan` computes (touching the
//!   same clips or overlapping spans on the same track).
//! - [`apply_plan_draft`] applies a whole plan to a copy; on any failure the
//!   original document is untouched.
//! - [`apply_plan_with_history`] applies a plan as **one undo step** with the
//!   project crate's [`History`] (push the state before, replace the
//!   document, undo restores it all in one go).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use editroom_project::{
    AssetId, Clip, ClipId, ClipKind, EditError, History, MIN_CLIP, MediaAsset, MediaKind, Project,
    Track, TrackId, TrackKind,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::{MagicError, Result};
use crate::ir::{
    ChoreographedStep, MagicEdit, MagicPlan, MagicTransition, MuteTarget, TransitionKind,
    parse_uuid,
};

/// The original's default clip colour (`RGBA(r: 0.16, g: 0.16, b: 0.2, a: 1)`).
pub fn default_color() -> Value {
    json!({ "r": 0.16, "g": 0.16, "b": 0.2, "a": 1.0 })
}

/// The original's default title style (`TextStyle()`); the original's
/// decoder requires both `color` and `text` keys on every clip.
pub fn default_text() -> Value {
    json!({
        "string": "Text",
        "fontName": "Helvetica",
        "bold": true,
        "size": 110.0,
        "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 },
        "x": 0.5,
        "y": 0.5,
    })
}

/// A new text (title) clip with the original's default keys and an empty
/// string, ready for a `Type` step (the original's `Clip(trackID:, kind: .text)`).
pub fn new_title_clip(track_id: TrackId, start: f64, duration: f64) -> Clip {
    let mut other = BTreeMap::new();
    other.insert("color".to_string(), default_color());
    let mut text = default_text();
    if let Some(object) = text.as_object_mut() {
        object.insert("string".to_string(), Value::String(String::new()));
    }
    other.insert("text".to_string(), text);
    Clip {
        id: Uuid::new_v4(),
        track_id,
        kind: ClipKind::Text,
        asset_id: None,
        start,
        duration,
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        link_id: None,
        other,
        ..Clip::default()
    }
}

/// A clip built from scratch (not through `append_asset`) gets the keys the
/// original's decoder requires (`color` and `text`).
fn ensure_clip_defaults(clip: &mut Clip) {
    clip.other
        .entry("color".to_string())
        .or_insert_with(default_color);
    clip.other
        .entry("text".to_string())
        .or_insert_with(default_text);
}

fn is_freeze(clip: &Clip) -> bool {
    clip.other
        .get("freeze")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn plays_source(clip: &Clip) -> bool {
    clip.uses_source() && !is_freeze(clip)
}

fn clamp_fades(clip: &mut Clip) {
    clip.fade_in = clip.fade_in.clamp(0.0, clip.duration);
    clip.fade_out = clip.fade_out.clamp(0.0, clip.duration - clip.fade_in);
}

/// `Clip.trimHead(to:)`: the source in point follows (original
/// `Project.swift:236–262`).
fn trim_head_to(clip: &mut Clip, t: f64) {
    let delta = t - clip.start;
    let new_source = clip.source_start + delta * clip.speed;
    clip.start = t;
    clip.duration -= delta;
    if plays_source(clip) {
        clip.source_start = new_source.max(0.0);
    }
    clamp_fades(clip);
}

/// `Clip.trimTail(to:)`.
fn trim_tail_to(clip: &mut Clip, t: f64) {
    clip.duration = t - clip.start;
    clamp_fades(clip);
}

fn min_clip_duration(project: &Project) -> f64 {
    let fps = if project.fps > 0.0 { project.fps } else { 30.0 };
    MIN_CLIP.max(1.0 / fps)
}

fn clip_index(project: &Project, id: ClipId) -> Option<usize> {
    project.clips.iter().position(|clip| clip.id == id)
}

fn clip_mut(project: &mut Project, id: ClipId) -> Result<&mut Clip> {
    let index = clip_index(project, id).ok_or(MagicError::UnknownClip(id))?;
    Ok(&mut project.clips[index])
}

fn track_exists(project: &Project, id: TrackId) -> bool {
    project.video_tracks.iter().any(|track| track.id == id)
        || project.audio_tracks.iter().any(|track| track.id == id)
}

fn ensure_grade_value(clip: &mut Clip) -> Value {
    clip.grade
        .as_ref()
        .and_then(|g| serde_json::to_value(g).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()))
}

fn store_grade(clip: &mut Clip, value: Value) {
    if let Ok(parsed) = serde_json::from_value::<editroom_project::ColorGrade>(value) {
        clip.grade = Some(parsed);
    }
    clip.other.remove("grade");
}

/// The original `Project.resolveOverlaps(keeping:)`: a kept clip lying
/// across another clip on its track cuts that clip's tail, head, or both
/// (creating a fresh right-hand piece).
fn resolve_overlaps(project: &mut Project, keeping: &HashSet<ClipId>) {
    const EPS: f64 = 1e-6;
    let mut rights: Vec<(ClipId, Uuid, f64, f64)> = Vec::new();
    let keeping_clips: Vec<Clip> = project
        .clips
        .iter()
        .filter(|clip| keeping.contains(&clip.id))
        .cloned()
        .collect();
    for placed in keeping_clips {
        let mut result: Vec<Clip> = Vec::with_capacity(project.clips.len() + 1);
        for candidate in project.clips.drain(..) {
            if keeping.contains(&candidate.id)
                || candidate.track_id != placed.track_id
                || candidate.end() <= placed.start + EPS
                || candidate.start >= placed.end() - EPS
            {
                result.push(candidate);
                continue;
            }
            let head = candidate.start < placed.start - EPS;
            let tail = candidate.end() > placed.end() + EPS;
            if head && tail {
                let mut right = candidate.clone();
                right.id = Uuid::new_v4();
                right.link_id = None;
                if let Some(link) = candidate.link_id {
                    rights.push((right.id, link, placed.start, placed.end()));
                }
                right.fade_in = 0.0;
                trim_head_to(&mut right, placed.end());
                let mut left = candidate;
                left.fade_out = 0.0;
                trim_tail_to(&mut left, placed.start);
                result.push(left);
                result.push(right);
            } else if head {
                let mut left = candidate;
                left.fade_out = 0.0;
                trim_tail_to(&mut left, placed.start);
                result.push(left);
            } else if tail {
                let mut right = candidate;
                right.fade_in = 0.0;
                trim_head_to(&mut right, placed.end());
                result.push(right);
            }
        }
        project.clips = result;
    }
    // Linked pieces split by something dropped across both: link the
    // right-hand pieces to each other when their partners span both kinds.
    let mut groups: HashMap<(Uuid, i64, i64), Vec<ClipId>> = HashMap::new();
    for (id, link, from, to) in &rights {
        groups
            .entry((
                *link,
                (*from * 1000.0).round() as i64,
                (*to * 1000.0).round() as i64,
            ))
            .or_default()
            .push(*id);
    }
    for pieces in groups.values() {
        if pieces.len() < 2 {
            continue;
        }
        let mut video_kind = false;
        let mut audio_kind = false;
        for id in pieces {
            if let Some(index) = clip_index(project, *id) {
                match project.clips[index].kind.track_kind() {
                    TrackKind::Video => video_kind = true,
                    TrackKind::Audio => audio_kind = true,
                }
            }
        }
        if !(video_kind && audio_kind) {
            continue;
        }
        let link = Uuid::new_v4();
        for id in pieces {
            if let Some(index) = clip_index(project, *id) {
                project.clips[index].link_id = Some(link);
            }
        }
    }
}

fn uuid_map(map: &BTreeMap<String, String>, what: &str) -> Result<HashMap<Uuid, Uuid>> {
    let mut out = HashMap::new();
    for (from, to) in map {
        out.insert(parse_uuid(from, what)?, parse_uuid(to, what)?);
    }
    Ok(out)
}

/// Checks every precondition of `edit` against `project` without changing
/// anything: the referenced clips, tracks and assets exist, a placed clip's
/// kind fits its track and its asset, trims stay inside the clip, a blade
/// has a piece id for every clip it names, a marker does not collide.
fn precheck_edit(project: &Project, edit: &MagicEdit) -> Result<()> {
    let min_dur = min_clip_duration(project);
    let need_clip = |id: ClipId| -> Result<()> {
        if project.clip(id).is_none() {
            Err(MagicError::UnknownClip(id))
        } else {
            Ok(())
        }
    };
    match edit {
        MagicEdit::Place { clips, asset } => {
            if let Some(asset_id) = asset
                && project.asset(*asset_id).is_none()
            {
                return Err(MagicError::UnknownAsset(*asset_id));
            }
            for clip in clips {
                let track = project
                    .track(clip.track_id)
                    .ok_or(MagicError::UnknownTrack(clip.track_id))?;
                if clip.kind.track_kind() != track.kind {
                    return Err(MagicError::InvalidPlan(format!(
                        "a {:?} clip cannot sit on a {} track",
                        clip.kind, track.kind
                    )));
                }
                match clip.kind {
                    ClipKind::Video | ClipKind::Image | ClipKind::Audio => {
                        let Some(asset_id) = clip.asset_id else {
                            return Err(MagicError::InvalidPlan(format!(
                                "a {:?} clip needs a library asset",
                                clip.kind
                            )));
                        };
                        let media = project
                            .asset(asset_id)
                            .ok_or(MagicError::UnknownAsset(asset_id))?;
                        let fits = match clip.kind {
                            ClipKind::Video => media.kind == MediaKind::Video,
                            ClipKind::Image => media.kind == MediaKind::Image,
                            // An audio clip may carry a video's own sound.
                            ClipKind::Audio => {
                                matches!(media.kind, MediaKind::Audio | MediaKind::Video)
                            }
                            _ => true,
                        };
                        if !fits {
                            return Err(MagicError::InvalidPlan(format!(
                                "a {:?} clip cannot use a {:?} asset ({})",
                                clip.kind, media.kind, media.name
                            )));
                        }
                    }
                    ClipKind::Text | ClipKind::Solid => {
                        if clip.asset_id.is_some() {
                            return Err(MagicError::InvalidPlan(format!(
                                "a {:?} clip cannot have a library asset",
                                clip.kind
                            )));
                        }
                    }
                }
                if clip.start < 0.0 {
                    return Err(MagicError::InvalidPlan(format!(
                        "cannot place a clip before 0 (start {})",
                        clip.start
                    )));
                }
            }
        }
        MagicEdit::TrimHead { clips, to, .. } => {
            let t = project.snap_frame(*to);
            for id in clips {
                let clip = project.clip(*id).ok_or(MagicError::UnknownClip(*id))?;
                if !(t > clip.start && t < clip.end()) || clip.end() - t < min_dur - 1e-9 {
                    return Err(MagicError::InvalidPlan(format!(
                        "trim head to {t:.3}s leaves clip {id} shorter than one frame or outside it ({}..{})",
                        clip.start,
                        clip.end()
                    )));
                }
            }
        }
        MagicEdit::TrimTail { clips, to, .. } => {
            let t = project.snap_frame(*to);
            for id in clips {
                let clip = project.clip(*id).ok_or(MagicError::UnknownClip(*id))?;
                if t - clip.start < min_dur - 1e-9 {
                    return Err(MagicError::InvalidPlan(format!(
                        "trim tail to {t:.3}s leaves clip {id} shorter than one frame (start {:.3}s)",
                        clip.start
                    )));
                }
            }
        }
        MagicEdit::Move {
            clips,
            from,
            to,
            tracks,
        } => {
            let delta = project.snap_frame(*to) - from;
            let map = uuid_map(tracks, "move track id")?;
            for id in clips {
                let clip = project.clip(*id).ok_or(MagicError::UnknownClip(*id))?;
                if clip.start + delta < -1e-9 {
                    return Err(MagicError::InvalidPlan(format!(
                        "moving clip {id} by {delta:.3}s puts it before 0"
                    )));
                }
                if let Some(track) = map.get(id)
                    && !track_exists(project, *track)
                {
                    return Err(MagicError::UnknownTrack(*track));
                }
            }
        }
        MagicEdit::Blade {
            clips,
            pieces,
            link,
            ..
        } => {
            let map = uuid_map(pieces, "blade piece id")?;
            if let Some(link) = link {
                parse_uuid(link, "blade link id")?;
            }
            for id in clips {
                need_clip(*id)?;
                if !map.contains_key(id) {
                    return Err(MagicError::InvalidPlan(format!(
                        "blade is missing the new clip id for clip {id}"
                    )));
                }
            }
        }
        MagicEdit::Remove { .. } => {}
        MagicEdit::Type { clip, .. }
        | MagicEdit::Gain { clip, .. }
        | MagicEdit::FadeIn { clip, .. }
        | MagicEdit::FadeOut { clip, .. }
        | MagicEdit::Look { clip, .. }
        | MagicEdit::Grade { clip, .. }
        | MagicEdit::Transition { clip, .. }
        | MagicEdit::SetFreeze { clip, .. } => need_clip(*clip)?,
        MagicEdit::SetSpeed { clips, .. }
        | MagicEdit::SetSpeedRamp { clips, .. }
        | MagicEdit::SetZoom { clips, .. }
        | MagicEdit::ClearZoom { clips, .. } => {
            for id in clips {
                need_clip(*id)?;
            }
        }
        MagicEdit::SetMute { target, .. } => match target {
            MuteTarget::Clip { clip } => need_clip(*clip)?,
            MuteTarget::Track { track } => {
                if !track_exists(project, *track) {
                    return Err(MagicError::UnknownTrack(*track));
                }
            }
        },
        MagicEdit::AddMarker { time, .. } => {
            let snapped = project.snap_frame(*time);
            let half_frame = 0.5 / project.fps.max(1e-9);
            if project
                .markers()
                .iter()
                .any(|marker| (marker.time - snapped).abs() < half_frame)
            {
                return Err(MagicError::Edit(EditError::MarkerAlreadyAt {
                    time: snapped,
                }));
            }
        }
        MagicEdit::AddTrack { kind, track } => {
            if let Some(existing) = project.track(*track)
                && existing.kind != *kind
            {
                return Err(MagicError::InvalidPlan(format!(
                    "track {track} already exists as a {} track, not {kind}",
                    existing.kind
                )));
            }
        }
        MagicEdit::Relayout { items, .. } => {
            for item in items {
                let Some(first) = item.clips.first() else {
                    continue;
                };
                let anchor = project
                    .clip(*first)
                    .ok_or(MagicError::UnknownClip(*first))?
                    .start;
                let delta = item.start - anchor;
                for id in &item.clips {
                    let clip = project.clip(*id).ok_or(MagicError::UnknownClip(*id))?;
                    if clip.start + delta < -1e-9 {
                        return Err(MagicError::InvalidPlan(format!(
                            "relayout puts clip {id} before 0"
                        )));
                    }
                }
            }
        }
        MagicEdit::SetFrame { .. } | MagicEdit::SetLoudness { .. } | MagicEdit::SetInOut { .. } => {
        }
    }
    Ok(())
}

/// Moves the JSON the Magic edits write into `Clip.other` (grade,
/// transitionIn, transform, text, freeze, ramp) into the typed project-model
/// fields, so the rest of the pipeline (render IR, renderer, save) sees them.
pub fn sync_typed_fields(project: &mut Project) {
    for clip in &mut project.clips {
        if let Some(v) = clip.other.remove("text")
            && let Ok(value) = serde_json::from_value::<editroom_project::TextStyle>(v)
        {
            clip.text = value;
        }
        if let Some(v) = clip.other.remove("grade")
            && let Ok(value) = serde_json::from_value::<editroom_project::ColorGrade>(v)
        {
            clip.grade = Some(value);
        }
        if let Some(v) = clip.other.remove("transitionIn")
            && let Ok(value) = serde_json::from_value::<editroom_project::Transition>(v)
        {
            clip.transition_in = Some(value);
        }
        if let Some(v) = clip.other.remove("transform")
            && let Ok(value) = serde_json::from_value::<editroom_project::ClipTransform>(v)
        {
            clip.transform = Some(value);
        }
        if let Some(v) = clip.other.remove("freeze")
            && let Some(on) = v.as_bool()
        {
            clip.freeze = Some(on);
        }
        if let Some(v) = clip.other.remove("ramp")
            && let Ok(value) = serde_json::from_value::<editroom_project::SpeedRamp>(v)
        {
            clip.ramp = Some(value);
        }
    }
}

/// Applies one edit to `project`. Every precondition is checked before
/// anything changes (`precheck_edit`), so an error leaves the project
/// exactly as it was — not partially edited. Every missing clip, track or
/// asset is a clear error and nothing panics.
pub fn apply_edit(project: &mut Project, edit: &MagicEdit) -> Result<()> {
    edit.validate()?;
    precheck_edit(project, edit)?;
    let min_dur = min_clip_duration(project);
    match edit {
        MagicEdit::Place { clips, .. } => {
            let mut keeping = HashSet::new();
            for mut clip in clips.clone() {
                if !track_exists(project, clip.track_id) {
                    return Err(MagicError::UnknownTrack(clip.track_id));
                }
                if clip.start < 0.0 {
                    return Err(MagicError::InvalidPlan(format!(
                        "cannot place a clip before 0 (start {})",
                        clip.start
                    )));
                }
                ensure_clip_defaults(&mut clip);
                keeping.insert(clip.id);
                project.clips.push(clip);
            }
            resolve_overlaps(project, &keeping);
        }
        MagicEdit::TrimHead { clips, to, .. } => {
            let t = project.snap_frame(*to);
            for id in clips {
                let clip = clip_mut(project, *id)?;
                if !(t > clip.start && t < clip.end()) {
                    return Err(MagicError::InvalidPlan(format!(
                        "trim head to {t:.3}s is outside clip {id} ({}..{})",
                        clip.start,
                        clip.end()
                    )));
                }
                if clip.end() - t < min_dur {
                    return Err(MagicError::InvalidPlan(format!(
                        "trim head to {t:.3}s leaves clip {id} shorter than one frame"
                    )));
                }
                trim_head_to(clip, t);
            }
            let keeping: HashSet<ClipId> = clips.iter().copied().collect();
            resolve_overlaps(project, &keeping);
        }
        MagicEdit::TrimTail { clips, to, .. } => {
            let t = project.snap_frame(*to);
            for id in clips {
                let clip = clip_mut(project, *id)?;
                if t - clip.start < min_dur - 1e-9 {
                    return Err(MagicError::InvalidPlan(format!(
                        "trim tail to {t:.3}s leaves clip {id} shorter than one frame (start {:.3}s)",
                        clip.start
                    )));
                }
                trim_tail_to(clip, t);
            }
            let keeping: HashSet<ClipId> = clips.iter().copied().collect();
            resolve_overlaps(project, &keeping);
        }
        MagicEdit::Move {
            clips,
            from,
            to,
            tracks,
        } => {
            let delta = project.snap_frame(*to) - from;
            let tracks = uuid_map(tracks, "move track id")?;
            for id in clips {
                let index = clip_index(project, *id).ok_or(MagicError::UnknownClip(*id))?;
                project.clips[index].start += delta;
                if project.clips[index].start < -1e-9 {
                    return Err(MagicError::InvalidPlan(format!(
                        "moving clip {id} by {delta:.3}s puts it before 0"
                    )));
                }
                if let Some(track) = tracks.get(id) {
                    if !track_exists(project, *track) {
                        return Err(MagicError::UnknownTrack(*track));
                    }
                    project.clips[index].track_id = *track;
                }
            }
            let keeping: HashSet<ClipId> = clips.iter().copied().collect();
            resolve_overlaps(project, &keeping);
        }
        MagicEdit::Blade {
            clips,
            at,
            pieces,
            link,
        } => {
            let at = project.snap_frame(*at);
            let pieces = uuid_map(pieces, "blade piece id")?;
            let link = match link {
                Some(link) => Some(parse_uuid(link, "blade link id")?),
                None => None,
            };
            let half_frame = 0.5 / project.fps.max(1e-9);
            for id in clips {
                let index = clip_index(project, *id).ok_or(MagicError::UnknownClip(*id))?;
                let original = project.clips[index].clone();
                if !(at > original.start + half_frame && at < original.end() - half_frame) {
                    continue;
                }
                let new_id = pieces.get(id).ok_or_else(|| {
                    MagicError::InvalidPlan(format!("blade is missing the new id for clip {id}"))
                })?;
                let mut right = original.clone();
                right.id = *new_id;
                right.link_id = if original.link_id.is_some() {
                    Some(link.unwrap_or_else(Uuid::new_v4))
                } else {
                    None
                };
                right.fade_in = 0.0;
                trim_head_to(&mut right, at);
                {
                    let left = &mut project.clips[index];
                    left.fade_out = 0.0;
                    trim_tail_to(left, at);
                }
                project.clips.push(right);
            }
        }
        MagicEdit::Remove { clips, ripple } => {
            if *ripple {
                project.ripple_delete(clips)?;
            } else {
                project.delete(clips)?;
            }
        }
        MagicEdit::Type { clip, text } => {
            let clip = clip_mut(project, *clip)?;
            clip.other.remove("text");
            clip.text.string = text.clone();
        }
        MagicEdit::Gain { clip, from, to } => {
            let value = ((from + (to - from)) * 10.0).round() / 10.0;
            let clip = clip_mut(project, *clip)?;
            clip.gain_db = value;
        }
        MagicEdit::FadeIn { clip, to } => {
            let clip = clip_mut(project, *clip)?;
            clip.fade_in = *to;
            clamp_fades(clip);
        }
        MagicEdit::FadeOut { clip, to } => {
            let clip = clip_mut(project, *clip)?;
            clip.fade_out = *to;
            clamp_fades(clip);
        }
        MagicEdit::Look { clip, name } => {
            let clip = clip_mut(project, *clip)?;
            let mut grade = ensure_grade_value(clip);
            let take_off = name.is_empty() || name.eq_ignore_ascii_case("none");
            if let Some(object) = grade.as_object_mut() {
                if take_off {
                    object.insert("look".to_string(), Value::Null);
                } else {
                    object.insert("look".to_string(), Value::String(name.clone()));
                }
            }
            store_grade(clip, grade);
        }
        MagicEdit::Grade { clip, key, to } => {
            let clip = clip_mut(project, *clip)?;
            let mut grade = ensure_grade_value(clip);
            key.set(&mut grade, *to);
            store_grade(clip, grade);
        }
        MagicEdit::Transition { clip, transition } => {
            let clip = clip_mut(project, *clip)?;
            clip.other
                .insert("transitionIn".to_string(), transition.to_json());
        }
        MagicEdit::SetSpeed { clips, speed } => {
            let speed = speed.clamp(0.05, 100.0);
            for id in clips {
                let clip = clip_mut(project, *id)?;
                let footage = clip.duration * clip.speed.max(1e-9);
                clip.speed = speed;
                clip.duration = (footage / speed).max(min_dur);
                clamp_fades(clip);
            }
        }
        MagicEdit::SetSpeedRamp { clips, ramp } => {
            for id in clips {
                let clip = clip_mut(project, *id)?;
                match ramp {
                    Some(ramp) => {
                        clip.other.insert("ramp".to_string(), ramp.to_json());
                    }
                    None => {
                        clip.other.remove("ramp");
                        clip.ramp = None;
                    }
                }
            }
        }
        MagicEdit::SetFrame { width, height } => {
            project.width = *width;
            project.height = *height;
        }
        MagicEdit::SetFreeze { clip, on } => {
            let clip = clip_mut(project, *clip)?;
            if *on {
                clip.other.insert("freeze".to_string(), Value::Bool(true));
            } else {
                clip.other.remove("freeze");
            }
        }
        MagicEdit::SetMute { target, muted } => match target {
            MuteTarget::Clip { clip } => {
                let clip = clip_mut(project, *clip)?;
                if *muted {
                    clip.other.insert("muted".to_string(), Value::Bool(true));
                } else {
                    clip.other.remove("muted");
                }
            }
            MuteTarget::Track { track } => {
                project.set_muted(*track, *muted)?;
            }
        },
        MagicEdit::SetLoudness {
            target_lufs,
            true_peak_db,
        } => {
            project.other.insert(
                "loudness".to_string(),
                json!({ "targetLUFS": target_lufs, "truePeakDB": true_peak_db }),
            );
        }
        MagicEdit::AddMarker { time, name } => {
            project.add_marker(*time, name.clone())?;
        }
        MagicEdit::SetZoom {
            clips,
            scale,
            mode,
            smooth,
        } => {
            let scale = scale.clamp(0.05, 10.0);
            for id in clips {
                let clip = clip_mut(project, *id)?;
                let length = clip.duration.max(1e-6);
                let move_len = (length * 0.25).clamp(0.5, 2.0).min(length / 2.0);
                let (p1, p2, p3, p4) = match mode {
                    crate::ir::ZoomMode::In => (0.0, move_len, length, length),
                    crate::ir::ZoomMode::Out => (0.0, 0.0, length - move_len, length),
                    crate::ir::ZoomMode::InOut => (0.0, move_len, length - move_len, length),
                };
                let mode_text = match mode {
                    crate::ir::ZoomMode::In => "in",
                    crate::ir::ZoomMode::Out => "out",
                    crate::ir::ZoomMode::InOut => "inOut",
                };
                let entry = clip
                    .other
                    .entry("transform".to_string())
                    .or_insert_with(|| json!({ "scale": 1.0, "x": 0.0, "y": 0.0 }));
                if !entry.is_object() {
                    *entry = json!({ "scale": 1.0, "x": 0.0, "y": 0.0 });
                }
                if let Some(object) = entry.as_object_mut() {
                    object.insert("scale".to_string(), json!(scale));
                    object.insert(
                        "zoom".to_string(),
                        json!({
                            "mode": mode_text,
                            "p1": p1,
                            "p2": p2,
                            "p3": p3,
                            "p4": p4,
                            "smooth": smooth,
                        }),
                    );
                }
            }
        }
        MagicEdit::ClearZoom { clips } => {
            for id in clips {
                let clip = clip_mut(project, *id)?;
                let remove = if let Some(transform) = clip.transform.as_mut() {
                    transform.zoom = None;
                    transform.x_move = None;
                    transform.y_move = None;
                    (transform.scale - 1.0).abs() < 1e-9
                        && transform.x.abs() < 1e-9
                        && transform.y.abs() < 1e-9
                } else {
                    false
                };
                if remove {
                    clip.transform = None;
                }
                clip.other.remove("transform");
            }
        }
        MagicEdit::SetInOut {
            in_point,
            out_point,
        } => {
            project.set_in_point(*in_point);
            project.set_out_point(*out_point);
        }
        MagicEdit::AddTrack { kind, track } => {
            if !track_exists(project, *track) {
                let mut fresh = Track::new(*kind);
                fresh.id = *track;
                match kind {
                    TrackKind::Video => project.video_tracks.push(fresh),
                    TrackKind::Audio => project.audio_tracks.push(fresh),
                }
            }
        }
        MagicEdit::Relayout { items, .. } => {
            for item in items {
                let Some(first) = item.clips.first() else {
                    continue;
                };
                let anchor = project
                    .clip(*first)
                    .ok_or(MagicError::UnknownClip(*first))?
                    .start;
                let delta = item.start - anchor;
                for id in &item.clips {
                    let clip = clip_mut(project, *id)?;
                    clip.start += delta;
                    if clip.start < -1e-9 {
                        return Err(MagicError::InvalidPlan(format!(
                            "relayout puts clip {id} before 0 (start {:.3}s)",
                            clip.start
                        )));
                    }
                }
            }
        }
    }
    sync_typed_fields(project);
    Ok(())
}

/// The hidden copy of the project an agent edits during a Magic run
/// (`MCPDraft`): edits change the draft, not the timeline; `undo` and `redo`
/// walk whole calls.
#[derive(Clone, Debug)]
pub struct MagicDraft {
    base: Project,
    project: Project,
    steps: Vec<Vec<MagicEdit>>,
    undone: Vec<Vec<MagicEdit>>,
}

impl MagicDraft {
    /// A draft starting from `project`.
    pub fn new(project: Project) -> MagicDraft {
        MagicDraft {
            base: project.clone(),
            project,
            steps: Vec::new(),
            undone: Vec::new(),
        }
    }

    /// The project the draft started from.
    pub fn base(&self) -> &Project {
        &self.base
    }

    /// The draft as it is now.
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// A fresh snapshot of the draft.
    pub fn snapshot(&self) -> Project {
        self.project.clone()
    }

    /// Every edit applied so far, in order.
    pub fn edits(&self) -> Vec<MagicEdit> {
        self.steps.iter().flatten().cloned().collect()
    }

    /// Whether there is a call to undo.
    pub fn can_undo(&self) -> bool {
        !self.steps.is_empty()
    }

    /// Whether there is a call to redo.
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Applies one tool call's edits to the draft as one undoable step. All
    /// or nothing: a failing edit leaves the draft as it was.
    pub fn apply(&mut self, edits: Vec<MagicEdit>) -> Result<()> {
        if edits.is_empty() {
            return Ok(());
        }
        let mut next = self.project.clone();
        for edit in &edits {
            apply_edit(&mut next, edit)?;
        }
        self.project = next;
        self.steps.push(edits);
        self.undone.clear();
        Ok(())
    }

    /// Undoes the last call; `Ok(false)` when there is none. Replaying the
    /// remaining steps can fail only if a recorded step stopped applying to
    /// the base (a bug); that is reported, never swallowed, and the draft is
    /// left as it was.
    pub fn undo(&mut self) -> Result<bool> {
        let Some(last) = self.steps.pop() else {
            return Ok(false);
        };
        self.undone.push(last);
        if let Err(error) = self.rebuild() {
            let restored = self.undone.pop().expect("the call just pushed");
            self.steps.push(restored);
            return Err(error);
        }
        Ok(true)
    }

    /// Redoes the last undone call; `Ok(false)` when there is none.
    pub fn redo(&mut self) -> Result<bool> {
        let Some(next) = self.undone.pop() else {
            return Ok(false);
        };
        self.steps.push(next);
        if let Err(error) = self.rebuild() {
            let restored = self.steps.pop().expect("the call just pushed");
            self.undone.push(restored);
            return Err(error);
        }
        Ok(true)
    }

    fn rebuild(&mut self) -> Result<()> {
        let mut project = self.base.clone();
        let steps = self.steps.clone();
        for group in &steps {
            for edit in group {
                apply_edit(&mut project, edit).map_err(|error| {
                    MagicError::InvalidPlan(format!(
                        "replaying a recorded draft step failed: {error}"
                    ))
                })?;
            }
        }
        self.project = project;
        Ok(())
    }

    /// The draft's edits as a plan on the base project (`MCPDraft.plan`).
    pub fn plan(&self) -> Result<MagicPlan> {
        plan_from_edits(&self.base, self.edits())
    }
}

/// One edit's footprint for the dependency graph (`MCPDraft.plan`).
#[derive(Default)]
struct Footprint {
    ids: HashSet<ClipId>,
    spans: Vec<(TrackId, f64, f64)>,
    barrier: bool,
    /// A plain delete: two of them only clash over the same clip.
    lift: bool,
    /// Only a clip's own setting: two only clash over the same clip.
    setting: bool,
    /// A transition: it needs the clip that touches it in place.
    transition: bool,
}

fn overlaps(a: &Footprint, b: &Footprint) -> bool {
    if a.barrier || b.barrier || !a.ids.is_disjoint(&b.ids) {
        return true;
    }
    if a.lift && b.lift {
        return false;
    }
    if a.setting && b.setting {
        return false;
    }
    let slack = if a.transition || b.transition {
        1e-3
    } else {
        -1e-6
    };
    for x in &a.spans {
        for y in &b.spans {
            if x.0 == y.0 && x.1 < y.2 + slack && y.1 < x.2 + slack {
                return true;
            }
        }
    }
    false
}

fn footprint_between(before: &Project, after: &Project, edit: &MagicEdit) -> Footprint {
    let mut print = Footprint {
        barrier: matches!(
            edit,
            MagicEdit::SetFrame { .. } | MagicEdit::SetInOut { .. } | MagicEdit::AddTrack { .. }
        ),
        lift: matches!(edit, MagicEdit::Remove { ripple: false, .. }),
        setting: matches!(
            edit,
            MagicEdit::Gain { .. }
                | MagicEdit::FadeIn { .. }
                | MagicEdit::FadeOut { .. }
                | MagicEdit::Look { .. }
                | MagicEdit::Grade { .. }
                | MagicEdit::SetMute { .. }
                | MagicEdit::SetZoom { .. }
                | MagicEdit::ClearZoom { .. }
                | MagicEdit::SetFreeze { .. }
        ),
        transition: matches!(edit, MagicEdit::Transition { .. }),
        ..Default::default()
    };
    let was: HashMap<ClipId, &Clip> = before.clips.iter().map(|clip| (clip.id, clip)).collect();
    let now: HashMap<ClipId, &Clip> = after.clips.iter().map(|clip| (clip.id, clip)).collect();
    for (id, clip) in &was {
        if now.get(id).copied() != Some(*clip) {
            print.ids.insert(*id);
            print.spans.push((clip.track_id, clip.start, clip.end()));
        }
    }
    for (id, clip) in &now {
        if was.get(id).copied() != Some(*clip) {
            print.ids.insert(*id);
            print.spans.push((clip.track_id, clip.start, clip.end()));
        }
    }
    print.ids.extend(edit.clip_ids());
    print
}

/// Turns a list of edits into a plan: each edit waits for the earlier edits
/// that touched the same clips or the same stretch of the same track
/// (`MCPDraft.plan` in the original). Returns an error when an edit cannot
/// be applied to `base`.
pub fn plan_from_edits(base: &Project, edits: Vec<MagicEdit>) -> Result<MagicPlan> {
    let mut project = base.clone();
    let mut prints: Vec<Footprint> = Vec::with_capacity(edits.len());
    for edit in &edits {
        let before = project.clone();
        apply_edit(&mut project, edit)?;
        prints.push(footprint_between(&before, &project, edit));
    }
    let mut ancestors: Vec<HashSet<usize>> = Vec::with_capacity(edits.len());
    let mut steps: Vec<ChoreographedStep> = Vec::with_capacity(edits.len());
    for (index, edit) in edits.iter().enumerate() {
        let mut after: Vec<usize> = Vec::new();
        let mut covered: HashSet<usize> = HashSet::new();
        // Nearest first, skipping edits already waited for through another
        // dependency.
        for j in (0..index).rev() {
            if !covered.contains(&j) && overlaps(&prints[index], &prints[j]) {
                after.push(j);
                covered.insert(j);
                covered.extend(ancestors[j].iter().copied());
            }
        }
        after.reverse();
        ancestors.push(covered);
        steps.push(ChoreographedStep {
            edit: edit.clone(),
            after,
            delay: 0.0,
            label: String::new(),
            perform_time: 0.0,
            at: 0.0,
        });
    }
    let mut plan = MagicPlan::new(steps);
    plan.choreograph()?;
    Ok(plan)
}

/// Applies every step of `plan` to a copy of `base` and returns the result.
/// Nothing is changed when any step fails.
pub fn apply_plan_draft(base: &Project, plan: &MagicPlan) -> Result<Project> {
    plan.validate()?;
    let mut project = base.clone();
    for step in &plan.steps {
        apply_edit(&mut project, &step.edit).map_err(|error| match error {
            MagicError::InvalidPlan(what) => {
                MagicError::InvalidPlan(format!("step {:?}: {what}", step.label))
            }
            other => other,
        })?;
    }
    Ok(project)
}

/// What [`apply_plan_with_history`] did.
#[derive(Clone, Debug)]
pub struct DraftApplyReport {
    /// Whether the document changed at all.
    pub changed: bool,
    /// How many undo steps applying the plan took (0 or 1).
    pub undo_steps: usize,
    /// The label on the single undo step.
    pub undo_label: String,
    /// The document after the plan.
    pub project: Project,
}

/// Applies `plan` to `project` as **one undo step**: the state before goes
/// on `history` under `label`, the document becomes the plan's result.
/// Undoing that one step restores the state from before every edit. On
/// failure the document and the history are untouched.
pub fn apply_plan_with_history(
    project: &mut Project,
    history: &mut History,
    plan: &MagicPlan,
    label: &str,
) -> Result<DraftApplyReport> {
    let before = project.clone();
    let after = apply_plan_draft(&before, plan)?;
    let changed = after != before;
    if changed {
        history.push(&before, label.to_string());
        *project = after;
    }
    Ok(DraftApplyReport {
        changed,
        undo_steps: usize::from(changed),
        undo_label: label.to_string(),
        project: project.clone(),
    })
}

/// A canonical, id-free view of a project for comparing two results (for
/// instance a draft's result with one built through the editor's API).
pub fn project_fingerprint(project: &Project) -> Value {
    fn round(value: f64) -> f64 {
        (value * 1e6).round() / 1e6
    }
    let mut clips: Vec<Value> = project
        .clips
        .iter()
        .map(|clip| {
            let asset = clip
                .asset_id
                .and_then(|id| project.asset(id))
                .map(|asset| format!("{} ({})", asset.name, asset.kind as u8 as char))
                .unwrap_or_default();
            let mut value = json!({
                "kind": format!("{:?}", clip.kind),
                "asset": asset,
                "start": round(clip.start),
                "duration": round(clip.duration),
                "source_start": round(clip.source_start),
                "speed": round(clip.speed),
                "gain_db": round(clip.gain_db),
                "fade_in": round(clip.fade_in),
                "fade_out": round(clip.fade_out),
                "linked": clip.link_id.is_some(),
                "grade": clip.grade.as_ref().and_then(|g| serde_json::to_value(g).ok()).unwrap_or(Value::Null),
                "transition": clip.transition_in.as_ref().and_then(|t| serde_json::to_value(t).ok()).unwrap_or(Value::Null),
                "text": if clip.kind == ClipKind::Text {
                    Value::String(clip.text.string.clone())
                } else {
                    Value::Null
                },
                "freeze": clip.freeze.map(Value::Bool).unwrap_or(Value::Null),
                "muted": clip.other.get("muted").cloned().unwrap_or(Value::Null),
                "ramp": clip.ramp.as_ref().and_then(|r| serde_json::to_value(r).ok()).unwrap_or(Value::Null),
                "transform": clip.transform.as_ref().and_then(|t| serde_json::to_value(t).ok()).unwrap_or(Value::Null),
            });
            // Track position by kind/index, not by random id.
            if let Some(object) = value.as_object_mut() {
                let video_index = project.video_tracks.iter().position(|t| t.id == clip.track_id);
                let audio_index = project.audio_tracks.iter().position(|t| t.id == clip.track_id);
                object.insert(
                    "track".to_string(),
                    match (video_index, audio_index) {
                        (Some(i), _) => json!(format!("V{}", i + 1)),
                        (_, Some(i)) => json!(format!("A{}", i + 1)),
                        _ => Value::Null,
                    },
                );
            }
            value
        })
        .collect();
    clips.sort_by_key(|value| value.to_string());
    let mut markers: Vec<Value> = project
        .markers()
        .iter()
        .map(|marker| json!({"time": round(marker.time), "name": marker.name}))
        .collect();
    markers.sort_by_key(|value| value.to_string());
    json!({
        "width": project.width,
        "height": project.height,
        "fps": round(project.fps),
        "video_tracks": project.video_tracks.iter().map(|t| json!({
            "hidden": t.hidden, "muted": t.muted, "locked": t.locked,
            "gain_db": round(t.gain_db), "name": t.name,
        })).collect::<Vec<_>>(),
        "audio_tracks": project.audio_tracks.iter().map(|t| json!({
            "hidden": t.hidden, "muted": t.muted, "solo": t.solo, "locked": t.locked,
            "gain_db": round(t.gain_db), "name": t.name,
        })).collect::<Vec<_>>(),
        "clips": clips,
        "markers": markers,
        "in_point": project.in_point.map(round),
        "out_point": project.out_point.map(round),
        "loudness": project.other.get("loudness").cloned().unwrap_or(Value::Null),
    })
}

static SAVE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes a project document to `path` atomically (scratch file beside it,
/// fsync, rename), the way the editor saves `.room` files. Used by the CLI
/// for a project it edited on a draft copy.
///
/// Why this exists next to `editroom-editor`'s own atomic writer
/// (`project_io::write_project_atomic`, `crates/editroom-editor/src/project_io.rs`):
/// that one is `pub(crate)` inside `Editor::save`/`SavePrepared` and only
/// writes the editor's own `self.project`. The CLI edits a `Project` draft
/// (every edit variant, one undo step on `History`) because `Editor` has no
/// public "replace the project" method, so it cannot call `Editor::save`.
/// `write_project_atomic` is not public and this crate must not modify
/// `editroom-editor` (core-parity owns it). Removal condition: once
/// `Editor::apply_project(Project, label)` exists (requested from
/// core-parity), the CLI applies the plan to an `Editor`, saves through
/// `Editor::save`, and this helper and its small duplication go away — the
/// duplicate ledger (`docs/DUPLICATES.tsv`) does not flag the two files
/// because their shared portion is only this ~30-line atomic-write ritual.
pub fn save_project_atomic(project: &Project, path: &Path) -> Result<()> {
    let path = std::path::absolute(path)?;
    if let Ok(metadata) = std::fs::metadata(&path)
        && !metadata.is_file()
    {
        return Err(MagicError::Unsupported(format!(
            "cannot save the project to {}: the target is not a regular file",
            path.display()
        )));
    }
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut saved = project.clone();
    saved.stamp_relative_paths(&folder);
    let text = saved.to_json()?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project.room".to_string());
    let scratch: PathBuf = folder.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SAVE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&scratch)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&scratch, &path)?;
        if let Ok(dir) = std::fs::File::open(&folder) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    written.map_err(MagicError::Io)
}

/// The audio asset a music bed uses: an explicitly chosen one, or the
/// library's music-like / longest audio asset.
pub fn pick_music_asset(project: &Project, chosen: Option<AssetId>) -> Option<&MediaAsset> {
    if let Some(id) = chosen
        && let Some(asset) = project.asset(id)
        && asset.kind == editroom_project::MediaKind::Audio
    {
        return Some(asset);
    }
    let mut audio: Vec<&MediaAsset> = project
        .assets
        .iter()
        .filter(|asset| asset.kind == editroom_project::MediaKind::Audio && asset.duration > 0.05)
        .collect();
    if audio.is_empty() {
        return None;
    }
    let music_words = [
        "music",
        "song",
        "soundtrack",
        "bgm",
        "track",
        "配乐",
        "音乐",
        "背景",
    ];
    if let Some(found) = audio.iter().find(|asset| {
        let name = asset.name.to_lowercase();
        music_words.iter().any(|word| name.contains(word))
    }) {
        return Some(found);
    }
    audio.sort_by(|a, b| {
        b.duration
            .partial_cmp(&a.duration)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    audio.first().copied()
}

/// For a transition kind name in a request ("叠化", "溶解", "wipe", …).
pub(crate) fn transition_kind_from_words(text: &str) -> Option<TransitionKind> {
    let t = text.to_lowercase();
    if t.contains("dip to black") || t.contains("黑场") {
        Some(TransitionKind::DipToBlack)
    } else if t.contains("wipe") || t.contains("划像") || t.contains("擦除") {
        Some(TransitionKind::Wipe)
    } else if t.contains("dissolve")
        || t.contains("叠化")
        || t.contains("溶解")
        || t.contains("淡化")
        || t.contains("转场")
        || t.contains("transition")
    {
        Some(TransitionKind::Dissolve)
    } else {
        None
    }
}

/// A helper for tests and callers: a transition of the given kind at 0.5 s.
pub fn default_transition(kind: TransitionKind) -> MagicTransition {
    MagicTransition {
        kind,
        duration: 0.5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::{History, MediaAsset, MediaKind};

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

    fn base_project() -> (Project, AssetId, AssetId, AssetId, Vec<ClipId>) {
        let mut project = Project::new(1920, 1080, 30.0);
        let a = video_asset(&mut project, "clip-a", 12.0, true);
        let b = video_asset(&mut project, "clip-b", 10.0, true);
        let m = audio_asset(&mut project, "music", 20.0);
        let v1 = project.video_tracks[0].id;
        let a1 = project.audio_tracks[0].id;
        let mut ids = Vec::new();
        for id in [a, b] {
            let link = Uuid::new_v4();
            let start = project.end_of_track(v1);
            let duration = 12.0_f64.min(if id == a { 12.0 } else { 10.0 });
            let mut v = new_title_clip(v1, start, duration);
            v.kind = ClipKind::Video;
            v.asset_id = Some(id);
            v.link_id = Some(link);
            let mut au = new_title_clip(a1, start, duration);
            au.kind = ClipKind::Audio;
            au.asset_id = Some(id);
            au.link_id = Some(link);
            ids.push(v.id);
            project.clips.push(v);
            project.clips.push(au);
        }
        project
            .clips
            .push(new_title_clip(project.audio_tracks[1].id, 0.0, 1.0));
        (project, a, b, m, ids)
    }

    #[test]
    fn trim_tail_then_remove_cuts_to_length() {
        let (project, _, _, _, _) = base_project();
        let clips: Vec<ClipId> = project.clips.iter().map(|c| c.id).collect();
        let trim: Vec<ClipId> = project
            .clips
            .iter()
            .filter(|c| c.start < 10.0 && c.end() > 10.0)
            .map(|c| c.id)
            .collect();
        let remove: Vec<ClipId> = project
            .clips
            .iter()
            .filter(|c| c.start >= 10.0 - 1e-6)
            .map(|c| c.id)
            .collect();
        let edits = vec![
            MagicEdit::TrimTail {
                clips: trim,
                from: 12.0,
                to: 10.0,
            },
            MagicEdit::Remove {
                clips: remove,
                ripple: false,
            },
        ];
        let mut copy = project.clone();
        for edit in &edits {
            apply_edit(&mut copy, edit).expect("applies");
        }
        assert!(copy.clips.iter().all(|c| c.end() <= 10.0 + 1e-9));
        assert!(!copy.clips.is_empty());
        let _ = clips;
    }

    #[test]
    fn place_overwrites_and_blade_splits_with_pieces() {
        let (project, a, ..) = base_project();
        let mut copy = project.clone();
        let v1 = copy.video_tracks[0].id;
        let mut placed = new_title_clip(v1, 2.0, 1.0);
        placed.kind = ClipKind::Video;
        placed.asset_id = Some(a);
        let placed_id = placed.id;
        apply_edit(
            &mut copy,
            &MagicEdit::Place {
                clips: vec![placed],
                asset: Some(a),
            },
        )
        .expect("place");
        assert!(copy.clip(placed_id).is_some());
        // The clip under 2..3 was cut into a head piece and a tail piece.
        let on_v1: Vec<&Clip> = copy.clips.iter().filter(|c| c.track_id == v1).collect();
        assert!(
            on_v1
                .iter()
                .any(|c| c.start < 2.0 && (c.end() - 2.0).abs() < 1e-3)
        );
        assert!(on_v1.iter().any(|c| (c.start - 3.0).abs() < 1e-3));

        let crossing: Vec<ClipId> = copy
            .clips
            .iter()
            .filter(|c| c.start < 5.0 && c.end() > 5.0)
            .map(|c| c.id)
            .collect();
        assert!(!crossing.is_empty());
        let pieces: BTreeMap<String, String> = crossing
            .iter()
            .map(|id| (id.to_string(), Uuid::new_v4().to_string()))
            .collect();
        let before = copy.clips.len();
        apply_edit(
            &mut copy,
            &MagicEdit::Blade {
                clips: crossing.clone(),
                at: 5.0,
                pieces,
                link: Some(Uuid::new_v4().to_string()),
            },
        )
        .expect("blade");
        assert!(copy.clips.len() > before);
        for id in crossing {
            let left = copy.clip(id).expect("left piece exists");
            assert!((left.end() - 5.0).abs() < 1e-3);
            assert_eq!(left.fade_out, 0.0);
        }
    }

    #[test]
    fn grade_look_transition_title_zoom_and_frame_land_in_the_document() {
        let (project, a, ..) = base_project();
        let mut copy = project.clone();
        let v1 = copy.video_tracks[0].id;
        let clip_id = copy
            .clips
            .iter()
            .find(|c| c.track_id == v1 && c.start < 0.1)
            .expect("first video clip")
            .id;
        let title = new_title_clip(copy.video_tracks[1].id, 0.0, 2.0);
        let title_id = title.id;
        let edits = vec![
            MagicEdit::Grade {
                clip: clip_id,
                key: crate::ir::MagicGradeKey::Temperature,
                to: 15.0,
            },
            MagicEdit::Look {
                clip: clip_id,
                name: "Warm film".to_string(),
            },
            MagicEdit::Transition {
                clip: clip_id,
                transition: MagicTransition::dissolve(0.5),
            },
            MagicEdit::SetZoom {
                clips: vec![clip_id],
                scale: 2.0,
                mode: crate::ir::ZoomMode::In,
                smooth: true,
            },
            MagicEdit::SetFrame {
                width: 1080,
                height: 1920,
            },
            MagicEdit::Place {
                clips: vec![title],
                asset: None,
            },
            MagicEdit::Type {
                clip: title_id,
                text: "Trip".to_string(),
            },
            MagicEdit::FadeIn {
                clip: title_id,
                to: 0.4,
            },
            MagicEdit::AddMarker {
                time: 1.0,
                name: "Intro".to_string(),
            },
            MagicEdit::SetMute {
                target: MuteTarget::Track {
                    track: copy.audio_tracks[0].id,
                },
                muted: true,
            },
            MagicEdit::SetLoudness {
                target_lufs: -14.0,
                true_peak_db: -1.0,
            },
            MagicEdit::SetSpeed {
                clips: vec![clip_id],
                speed: 2.0,
            },
        ];
        for edit in &edits {
            apply_edit(&mut copy, edit).expect("edit applies");
        }
        let clip = copy.clip(clip_id).expect("clip exists");
        let grade = clip.grade.as_ref().expect("grade object");
        assert_eq!(grade.temperature, 15.0);
        assert_eq!(grade.look.as_deref(), Some("Warm film"));
        assert_eq!(
            clip.transition_in.as_ref().map(|t| t.kind),
            Some(editroom_project::TransitionKind::Dissolve)
        );
        let transform = clip.transform.as_ref().expect("transform");
        assert_eq!(transform.scale, 2.0);
        assert!(transform.zoom.is_some());
        assert_eq!(copy.width, 1080);
        assert_eq!(copy.height, 1920);
        let title = copy.clip(title_id).expect("title exists");
        assert_eq!(title.kind, ClipKind::Text);
        assert_eq!(title.text.string, "Trip");
        assert_eq!(title.fade_in, 0.4);
        assert!(copy.markers().iter().any(|m| m.name == "Intro"));
        assert!(copy.audio_tracks[0].muted);
        assert_eq!(copy.other["loudness"]["targetLUFS"], json!(-14.0));
        assert_eq!(clip.speed, 2.0);
        // The JSON is still a valid project document.
        let text = copy.to_json().expect("saves");
        let back = Project::from_json(&text).expect("loads");
        assert_eq!(back.width, 1080);
        let _ = a;
    }

    #[test]
    fn a_plan_applies_atomically_and_undoes_in_one_step() {
        let (project, ..) = base_project();
        let v1 = project.video_tracks[0].id;
        let first = project
            .clips
            .iter()
            .find(|c| c.track_id == v1)
            .expect("video clip")
            .id;
        let edits = vec![
            MagicEdit::Gain {
                clip: first,
                from: 0.0,
                to: -3.0,
            },
            MagicEdit::FadeIn {
                clip: first,
                to: 0.5,
            },
            MagicEdit::SetFrame {
                width: 1080,
                height: 1920,
            },
        ];
        let plan = plan_from_edits(&project, edits).expect("plan");
        assert_eq!(plan.steps.len(), 3);
        // The second edit waits for the first (same clip), the frame change
        // waits for everything.
        assert_eq!(plan.steps[1].after, vec![0]);
        assert_eq!(plan.steps[2].after, vec![1]);

        let mut doc = project.clone();
        let mut history = History::new();
        let report =
            apply_plan_with_history(&mut doc, &mut history, &plan, "Magic: test").expect("apply");
        assert!(report.changed);
        assert_eq!(report.undo_steps, 1);
        assert_eq!(history.labels().count(), 1);
        assert_eq!(doc.clip(first).expect("clip").gain_db, -3.0);
        assert_eq!(doc.width, 1080);
        match history.undo(&mut doc) {
            Some(label) => assert_eq!(label, "Magic: test"),
            None => panic!("one step undoes the whole plan"),
        }
        assert_eq!(doc, project, "the whole plan undone in one step");
    }

    #[test]
    fn a_failing_step_leaves_the_document_untouched() {
        let (project, ..) = base_project();
        let missing = Uuid::new_v4();
        let plan = MagicPlan::new(vec![ChoreographedStep {
            edit: MagicEdit::Gain {
                clip: missing,
                from: 0.0,
                to: -3.0,
            },
            after: vec![],
            delay: 0.0,
            label: String::new(),
            perform_time: 0.0,
            at: 0.0,
        }]);
        let mut doc = project.clone();
        let mut history = History::new();
        let error = apply_plan_with_history(&mut doc, &mut history, &plan, "Magic")
            .expect_err("unknown clip");
        assert!(matches!(error, MagicError::UnknownClip(_)));
        assert_eq!(doc, project);
        assert!(!history.can_undo());
    }

    #[test]
    fn draft_undo_redo_walks_whole_calls() {
        let (project, ..) = base_project();
        let v1 = project.video_tracks[0].id;
        let first = project
            .clips
            .iter()
            .find(|c| c.track_id == v1)
            .expect("clip")
            .id;
        let mut draft = MagicDraft::new(project.clone());
        draft
            .apply(vec![MagicEdit::Gain {
                clip: first,
                from: 0.0,
                to: -6.0,
            }])
            .expect("gain");
        draft
            .apply(vec![MagicEdit::SetFrame {
                width: 1080,
                height: 1080,
            }])
            .expect("frame");
        assert_eq!(draft.project().clip(first).expect("clip").gain_db, -6.0);
        assert!(draft.undo().expect("undo"));
        assert_eq!(draft.project().width, 1920);
        assert_eq!(draft.project().clip(first).expect("clip").gain_db, -6.0);
        assert!(draft.undo().expect("undo"));
        assert_eq!(draft.project(), &project);
        assert!(!draft.undo().expect("nothing to undo"));
        assert!(draft.redo().expect("redo"));
        assert_eq!(draft.project().clip(first).expect("clip").gain_db, -6.0);
        assert_eq!(
            draft
                .plan()
                .expect("plan from the current draft")
                .steps
                .len(),
            1
        );
        assert!(draft.redo().expect("redo"));
        assert_eq!(draft.project().width, 1080);
        let plan = draft.plan().expect("plan from draft edits");
        assert_eq!(plan.steps.len(), 2);
    }

    #[test]
    fn a_failed_edit_leaves_the_project_untouched_and_prechecks_place() {
        let (project, ..) = base_project();
        let v1 = project.video_tracks[0].id;
        let a1 = project.audio_tracks[0].id;
        let first = project
            .clips
            .iter()
            .find(|clip| clip.track_id == v1)
            .expect("clip")
            .id;
        // A trim naming one good and one unknown clip changes nothing (it
        // used to trim the first and then fail on the second).
        let mut copy = project.clone();
        let error = apply_edit(
            &mut copy,
            &MagicEdit::TrimTail {
                clips: vec![first, Uuid::new_v4()],
                from: 12.0,
                to: 10.0,
            },
        )
        .expect_err("unknown clip");
        assert!(matches!(error, MagicError::UnknownClip(_)));
        assert_eq!(copy, project, "no partial mutation");

        // A video clip on an audio track is refused before anything moves.
        let mut bad_track = new_title_clip(a1, 20.0, 1.0);
        bad_track.kind = ClipKind::Video;
        bad_track.asset_id = Some(project.assets[0].id);
        let error = apply_edit(
            &mut copy,
            &MagicEdit::Place {
                clips: vec![bad_track],
                asset: Some(project.assets[0].id),
            },
        )
        .expect_err("video on audio track");
        assert!(matches!(error, MagicError::InvalidPlan(_)), "{error:?}");
        assert_eq!(copy, project);

        // A missing library asset is a clear UnknownAsset error.
        let mut missing_asset = new_title_clip(v1, 20.0, 1.0);
        missing_asset.kind = ClipKind::Video;
        missing_asset.asset_id = Some(Uuid::new_v4());
        let error = apply_edit(
            &mut copy,
            &MagicEdit::Place {
                clips: vec![missing_asset],
                asset: None,
            },
        )
        .expect_err("unknown asset");
        assert!(matches!(error, MagicError::UnknownAsset(_)), "{error:?}");
        assert_eq!(copy, project);

        // A text clip carrying an asset is refused.
        let mut bad_title = new_title_clip(v1, 20.0, 1.0);
        bad_title.asset_id = Some(project.assets[0].id);
        let error = apply_edit(
            &mut copy,
            &MagicEdit::Place {
                clips: vec![bad_title],
                asset: None,
            },
        )
        .expect_err("text with asset");
        assert!(matches!(error, MagicError::InvalidPlan(_)), "{error:?}");
        assert_eq!(copy, project);
    }

    #[test]
    fn a_blade_without_a_piece_id_for_a_named_clip_is_an_error() {
        let (project, ..) = base_project();
        let v1 = project.video_tracks[0].id;
        let first = project
            .clips
            .iter()
            .find(|clip| clip.track_id == v1)
            .expect("clip")
            .id;
        let mut copy = project.clone();
        let error = apply_edit(
            &mut copy,
            &MagicEdit::Blade {
                clips: vec![first],
                at: 5.0,
                pieces: BTreeMap::new(),
                link: None,
            },
        )
        .expect_err("missing piece mapping");
        assert!(
            matches!(&error, MagicError::InvalidPlan(what) if what.contains("missing")),
            "{error:?}"
        );
        assert_eq!(copy, project);
    }

    #[test]
    fn an_added_marker_on_top_of_an_existing_one_is_a_clear_error() {
        let (mut project, ..) = base_project();
        project.add_marker(1.0, "Intro").expect("marker at 1s");
        let before = project.clone();
        let error = apply_edit(
            &mut project,
            &MagicEdit::AddMarker {
                time: 1.0,
                name: "Other".to_string(),
            },
        )
        .expect_err("marker collision");
        assert!(matches!(
            error,
            MagicError::Edit(EditError::MarkerAlreadyAt { .. })
        ));
        assert_eq!(project, before);
    }

    #[test]
    fn fingerprint_ignores_ids_but_not_content() {
        let (project, ..) = base_project();
        let mut copy = project.clone();
        for clip in &mut copy.clips {
            clip.id = Uuid::new_v4();
            clip.link_id = clip.link_id.map(|_| Uuid::new_v4());
        }
        assert_eq!(project_fingerprint(&project), project_fingerprint(&copy));
        copy.width = 1080;
        assert_ne!(project_fingerprint(&project), project_fingerprint(&copy));
    }
}

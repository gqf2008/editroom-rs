//! Human-readable previews of a plan: one line per step with the action,
//! the target and its parameters. Used by `--dry-run` and the CLI's text
//! output; nothing here changes the project.

use editroom_project::{Clip, ClipId, Project, TrackKind};
use serde_json::Value;

use crate::ir::{MagicEdit, MagicPlan, MuteTarget};

fn short_id(id: ClipId) -> String {
    let text = id.to_string();
    text.chars().take(8).collect()
}

fn clip_label(project: Option<&Project>, id: ClipId) -> String {
    match project.and_then(|project| project.clip(id)) {
        Some(clip) => {
            let name = if clip.kind == editroom_project::ClipKind::Text {
                let text = clip
                    .other
                    .get("text")
                    .and_then(|t| t.get("string"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if text.trim().is_empty() {
                    "Text".to_string()
                } else {
                    format!("\"{}\"", text.trim())
                }
            } else if clip.kind == editroom_project::ClipKind::Solid {
                "Solid".to_string()
            } else {
                clip.asset_id
                    .and_then(|asset| project.and_then(|p| p.asset(asset)))
                    .map(|asset| asset.name.clone())
                    .unwrap_or_else(|| format!("{:?}", clip.kind))
            };
            format!("{name} ({})", short_id(id))
        }
        None => short_id(id),
    }
}

fn clips_label(project: Option<&Project>, ids: &[ClipId]) -> String {
    if ids.is_empty() {
        return "no clips".to_string();
    }
    ids.iter()
        .map(|id| clip_label(project, *id))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_seconds(value: f64) -> String {
    let mut text = format!("{value:.2}");
    while text.ends_with('0') && text.contains('.') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text.push('s');
    text
}

fn track_label(project: Option<&Project>, track: editroom_project::TrackId) -> String {
    match project {
        Some(project) => {
            if let Some(index) = project.video_tracks.iter().position(|t| t.id == track) {
                format!("V{}", index + 1)
            } else if let Some(index) = project.audio_tracks.iter().position(|t| t.id == track) {
                format!("A{}", index + 1)
            } else {
                format!("track {}", short_id(track))
            }
        }
        None => format!("track {}", short_id(track)),
    }
}

fn placed_clip_label(project: Option<&Project>, clip: &Clip) -> String {
    let kind = match clip.kind {
        editroom_project::ClipKind::Video => "video",
        editroom_project::ClipKind::Audio => "audio",
        editroom_project::ClipKind::Image => "image",
        editroom_project::ClipKind::Solid => "solid",
        editroom_project::ClipKind::Text => "text",
    };
    let name = if clip.kind == editroom_project::ClipKind::Text {
        "title".to_string()
    } else {
        clip.asset_id
            .and_then(|asset| project.and_then(|p| p.asset(asset)))
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| "clip".to_string())
    };
    format!(
        "{kind} {name} on {} from {} for {}",
        track_label(project, clip.track_id),
        fmt_seconds(clip.start),
        fmt_seconds(clip.duration)
    )
}

impl MagicEdit {
    /// The edit as one human-readable line: action, target, parameters.
    pub fn describe(&self, project: Option<&Project>) -> String {
        match self {
            MagicEdit::Place { clips, .. } => {
                let parts: Vec<String> = clips
                    .iter()
                    .map(|clip| placed_clip_label(project, clip))
                    .collect();
                format!("Place {} clip(s): {}", clips.len(), parts.join("; "))
            }
            MagicEdit::TrimHead { clips, to, .. } => format!(
                "Trim head of {} to {}",
                clips_label(project, clips),
                fmt_seconds(*to)
            ),
            MagicEdit::TrimTail { clips, to, .. } => format!(
                "Trim tail of {} to {}",
                clips_label(project, clips),
                fmt_seconds(*to)
            ),
            MagicEdit::Move {
                clips,
                from,
                to,
                tracks,
            } => {
                let mut text = format!(
                    "Move {} from {} to {}",
                    clips_label(project, clips),
                    fmt_seconds(*from),
                    fmt_seconds(*to)
                );
                if !tracks.is_empty() {
                    text.push_str(&format!(" ({} track change(s))", tracks.len()));
                }
                text
            }
            MagicEdit::Blade { clips, at, .. } => format!(
                "Cut {} at {}",
                clips_label(project, clips),
                fmt_seconds(*at)
            ),
            MagicEdit::Remove { clips, ripple } => format!(
                "Delete {} ({})",
                clips_label(project, clips),
                if *ripple { "ripple" } else { "leave gap" }
            ),
            MagicEdit::Type { clip, text } => {
                format!("Type \"{text}\" into title {}", clip_label(project, *clip))
            }
            MagicEdit::Gain { clip, to, .. } => {
                format!("Set gain of {} to {:.1} dB", clip_label(project, *clip), to)
            }
            MagicEdit::FadeIn { clip, to } => {
                format!(
                    "Fade in {} over {}",
                    clip_label(project, *clip),
                    fmt_seconds(*to)
                )
            }
            MagicEdit::FadeOut { clip, to } => {
                format!(
                    "Fade out {} over {}",
                    clip_label(project, *clip),
                    fmt_seconds(*to)
                )
            }
            MagicEdit::Look { clip, name } => {
                if name.is_empty() || name.eq_ignore_ascii_case("none") {
                    format!("Take the look off {}", clip_label(project, *clip))
                } else {
                    format!("Give {} the {name} look", clip_label(project, *clip))
                }
            }
            MagicEdit::Grade { clip, key, to } => format!(
                "Set {} of {} to {:.2}",
                key.label(),
                clip_label(project, *clip),
                to
            ),
            MagicEdit::Transition { clip, transition } => format!(
                "Add {} ({}) into {}",
                transition.kind.label(),
                fmt_seconds(transition.duration),
                clip_label(project, *clip)
            ),
            MagicEdit::SetSpeed { clips, speed } => {
                format!("Set speed of {} to ×{speed}", clips_label(project, clips))
            }
            MagicEdit::SetSpeedRamp { clips, ramp } => format!(
                "{} speed ramp on {}",
                if ramp.is_some() { "Set" } else { "Clear" },
                clips_label(project, clips)
            ),
            MagicEdit::SetFrame { width, height } => {
                format!("Set frame to {width}×{height}")
            }
            MagicEdit::SetFreeze { clip, on } => format!(
                "{} {}",
                if *on { "Freeze" } else { "Unfreeze" },
                clip_label(project, *clip)
            ),
            MagicEdit::SetMute { target, muted } => match target {
                MuteTarget::Clip { clip } => format!(
                    "{} {}",
                    if *muted { "Mute" } else { "Unmute" },
                    clip_label(project, *clip)
                ),
                MuteTarget::Track { track } => format!(
                    "{} {}",
                    if *muted { "Mute" } else { "Unmute" },
                    track_label(project, *track)
                ),
            },
            MagicEdit::SetLoudness {
                target_lufs,
                true_peak_db,
            } => format!("Set loudness target to {target_lufs:.1} LUFS, {true_peak_db:.1} dBTP"),
            MagicEdit::AddMarker { time, name } => {
                format!("Add marker \"{name}\" at {}", fmt_seconds(*time))
            }
            MagicEdit::SetZoom {
                clips,
                scale,
                mode,
                smooth,
            } => format!(
                "Zoom {:?} ×{scale}{} on {}",
                mode,
                if *smooth { "" } else { " (linear)" },
                clips_label(project, clips)
            ),
            MagicEdit::ClearZoom { clips } => {
                format!("Take the zoom off {}", clips_label(project, clips))
            }
            MagicEdit::SetInOut {
                in_point,
                out_point,
            } => match (in_point, out_point) {
                (None, None) => "Clear in and out points".to_string(),
                (inn, out) => format!(
                    "Set in/out to {} / {}",
                    inn.map(fmt_seconds).unwrap_or_else(|| "none".to_string()),
                    out.map(fmt_seconds).unwrap_or_else(|| "none".to_string())
                ),
            },
            MagicEdit::AddTrack { kind, track } => {
                let label = match kind {
                    TrackKind::Video => "video",
                    TrackKind::Audio => "audio",
                };
                format!("Add {label} track {}", short_id(*track))
            }
            MagicEdit::Relayout { items, .. } => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|item| {
                        format!(
                            "{} → {}",
                            clips_label(project, &item.clips),
                            fmt_seconds(item.start)
                        )
                    })
                    .collect();
                format!("Relayout {} group(s): {}", items.len(), parts.join("; "))
            }
        }
    }
}

/// One edit described as a single human-readable line (the free function
/// form of [`MagicEdit::describe`]).
pub fn describe_edit(edit: &MagicEdit, project: Option<&Project>) -> String {
    edit.describe(project)
}

impl MagicPlan {
    /// The whole plan as text: one line per step with its index, label,
    /// description, dependencies and timing. `project` names the target
    /// clips; `None` falls back to short ids.
    pub fn preview(&self, project: Option<&Project>) -> String {
        let mut out = String::new();
        for (index, step) in self.steps.iter().enumerate() {
            let mut line = format!(
                "{:>2}. [{}] {}",
                index + 1,
                step.label,
                step.edit.describe(project)
            );
            if !step.after.is_empty() {
                let deps: Vec<String> =
                    step.after.iter().map(|dep| (dep + 1).to_string()).collect();
                line.push_str(&format!("  (after: {})", deps.join(", ")));
            }
            if step.delay > 0.0 {
                line.push_str(&format!("  (delay: {:.2}s)", step.delay));
            }
            if step.at > 0.0 {
                line.push_str(&format!("  (at: {:.2}s)", step.at));
            }
            out.push_str(&line);
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use crate::draft::plan_from_edits;
    use crate::ir::{MagicEdit, MagicPlan};
    use editroom_project::{Clip, ClipKind, Project};
    use std::collections::BTreeMap;
    use uuid::Uuid;

    #[test]
    fn each_edit_describes_its_action_target_and_parameters() {
        let project = Project::new(1920, 1080, 30.0);
        let id = Uuid::new_v4();
        let edits = vec![
            MagicEdit::Gain {
                clip: id,
                from: 0.0,
                to: -2.0,
            },
            MagicEdit::AddMarker {
                time: 5.0,
                name: "Intro".to_string(),
            },
            MagicEdit::SetFrame {
                width: 1080,
                height: 1920,
            },
            MagicEdit::Place {
                clips: vec![Clip {
                    id: Uuid::new_v4(),
                    track_id: Uuid::new_v4(),
                    kind: ClipKind::Text,
                    asset_id: None,
                    start: 0.0,
                    duration: 2.0,
                    source_start: 0.0,
                    speed: 1.0,
                    gain_db: 0.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    link_id: None,
                    other: BTreeMap::new(),
                    ..Clip::default()
                }],
                asset: None,
            },
        ];
        for edit in edits {
            let text = edit.describe(Some(&project));
            assert!(text.len() > 5, "{text}");
        }
        let plan: MagicPlan = plan_from_edits(&project, Vec::new()).expect("empty plan");
        assert_eq!(plan.preview(Some(&project)), "");
    }

    #[test]
    fn preview_of_a_real_plan_has_one_line_per_step() {
        let project = Project::new(1920, 1080, 30.0);
        let edits = vec![
            MagicEdit::SetFrame {
                width: 1080,
                height: 1920,
            },
            MagicEdit::AddMarker {
                time: 1.0,
                name: "Mark".to_string(),
            },
        ];
        let plan = plan_from_edits(&project, edits).expect("plan");
        let text = plan.preview(Some(&project));
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("Set frame to 1080×1920"));
        assert!(text.contains("Add marker \"Mark\" at 1s"));
    }
}

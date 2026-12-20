//! Localized descriptions of Magic plan steps (the app layer).
//!
//! `editroom_magic::describe_edit` stays English (it is the CLI / MCP / log
//! preview and the crate's public contract); the Magic panel renders these
//! four-language descriptions instead. Both `match`es here are exhaustive
//! over `MagicEdit` and its helper enums, so a new edit variant fails to
//! compile until it has a localized description in all four languages.

use editroom_magic::{MagicEdit, MagicGradeKey, MagicPlan, MuteTarget, TransitionKind, ZoomMode};
use editroom_project::{Clip, ClipId, ClipKind, Project};
use serde_json::Value;

use super::{Key, Lang, look_name_for, tr, tr_plural};

fn short_id(id: ClipId) -> String {
    id.to_string().chars().take(8).collect()
}

/// Seconds the way the plan preview writes them (`2`, `1.5`, `0.25` + `s`).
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

fn clip_label(lang: Lang, project: Option<&Project>, id: ClipId) -> String {
    match project.and_then(|project| project.clip(id)) {
        Some(clip) => {
            let name = match clip.kind {
                ClipKind::Text => {
                    let text = clip
                        .other
                        .get("text")
                        .and_then(|t| t.get("string"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if text.trim().is_empty() {
                        tr(lang, Key::MagicLineNameText).to_string()
                    } else {
                        format!("\"{}\"", text.trim())
                    }
                }
                ClipKind::Solid => tr(lang, Key::MagicLineNameSolid).to_string(),
                _ => clip
                    .asset_id
                    .and_then(|asset| project.and_then(|p| p.asset(asset)))
                    .map(|asset| asset.name.clone())
                    .unwrap_or_else(|| format!("{:?}", clip.kind)),
            };
            format!("{name} ({})", short_id(id))
        }
        None => short_id(id),
    }
}

fn clips_label(lang: Lang, project: Option<&Project>, ids: &[ClipId]) -> String {
    if ids.is_empty() {
        return tr(lang, Key::MagicLineNoClips).to_string();
    }
    ids.iter()
        .map(|id| clip_label(lang, project, *id))
        .collect::<Vec<_>>()
        .join(", ")
}

fn track_label(lang: Lang, project: Option<&Project>, track: editroom_project::TrackId) -> String {
    if let Some(project) = project {
        if let Some(index) = project.video_tracks.iter().position(|t| t.id == track) {
            return format!("V{}", index + 1);
        }
        if let Some(index) = project.audio_tracks.iter().position(|t| t.id == track) {
            return format!("A{}", index + 1);
        }
    }
    crate::tf!(tr(lang, Key::MagicLineTrackFallback), short_id(track))
}

fn placed_clip_label(lang: Lang, project: Option<&Project>, clip: &Clip) -> String {
    let kind = match clip.kind {
        ClipKind::Video => tr(lang, Key::MagicLineKindVideo),
        ClipKind::Audio => tr(lang, Key::MagicLineKindAudio),
        ClipKind::Image => tr(lang, Key::MagicLineKindImage),
        ClipKind::Solid => tr(lang, Key::MagicLineKindSolid),
        ClipKind::Text => tr(lang, Key::MagicLineKindText),
    };
    let name = if clip.kind == ClipKind::Text {
        tr(lang, Key::MagicLineNameTitle).to_string()
    } else {
        clip.asset_id
            .and_then(|asset| project.and_then(|p| p.asset(asset)))
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| tr(lang, Key::MagicLineNameClip).to_string())
    };
    crate::tf!(
        tr(lang, Key::MagicLinePlacedClip),
        kind,
        name,
        track_label(lang, project, clip.track_id),
        fmt_seconds(clip.start),
        fmt_seconds(clip.duration)
    )
}

fn grade_label(lang: Lang, key: MagicGradeKey) -> &'static str {
    // Saturation/Temperature keep the `editroom_magic` wording ("Saturation",
    // "Temperature") with dedicated keys; the inspector's shorter field labels
    // ("Saturate", "Temp") are a different context and stay unchanged.
    match key {
        MagicGradeKey::Exposure => tr(lang, Key::InspectorExposure),
        MagicGradeKey::Contrast => tr(lang, Key::InspectorContrast),
        MagicGradeKey::Saturation => tr(lang, Key::MagicLineGradeSaturation),
        MagicGradeKey::Temperature => tr(lang, Key::MagicLineGradeTemperature),
        MagicGradeKey::Tint => tr(lang, Key::InspectorTint),
    }
}

fn transition_label(lang: Lang, kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Dissolve => tr(lang, Key::InspectorDissolve),
        TransitionKind::DipToBlack => tr(lang, Key::InspectorDipToBlack),
        TransitionKind::Wipe => tr(lang, Key::InspectorWipe),
    }
}

fn zoom_mode_label(lang: Lang, mode: ZoomMode) -> &'static str {
    match mode {
        ZoomMode::In => tr(lang, Key::MagicLineZoomModeIn),
        ZoomMode::Out => tr(lang, Key::MagicLineZoomModeOut),
        ZoomMode::InOut => tr(lang, Key::MagicLineZoomModeInOut),
    }
}

/// The cursor tag of an edit (`MagicEdit::label` in the app language; a
/// user's own title text or relayout label passes through as stored).
pub(crate) fn edit_label(lang: Lang, edit: &MagicEdit) -> String {
    match edit {
        MagicEdit::Place { clips, .. } => match clips.first().map(|clip| clip.kind) {
            Some(ClipKind::Audio) => tr(lang, Key::MagicLineLabelMusic).to_string(),
            Some(ClipKind::Text) => tr(lang, Key::MagicLineLabelTitle).to_string(),
            _ => tr(lang, Key::MagicLineLabelPlace).to_string(),
        },
        MagicEdit::TrimHead { .. } | MagicEdit::TrimTail { .. } => {
            tr(lang, Key::MagicLineLabelTrim).to_string()
        }
        MagicEdit::Move { .. } => tr(lang, Key::MagicLineLabelMove).to_string(),
        MagicEdit::Blade { .. } => tr(lang, Key::MagicLineLabelCut).to_string(),
        MagicEdit::Remove { .. } => tr(lang, Key::MagicLineLabelDelete).to_string(),
        MagicEdit::Type { text, .. } => text.clone(),
        MagicEdit::Gain { to, .. } => {
            crate::tf!(tr(lang, Key::MagicLineLabelGainDb), to.round()).replace('-', "−")
        }
        MagicEdit::FadeIn { .. } => tr(lang, Key::MagicLineLabelFadeIn).to_string(),
        MagicEdit::FadeOut { .. } => tr(lang, Key::MagicLineLabelFadeOut).to_string(),
        MagicEdit::Look { name, .. } => look_name_for(lang, name)
            .map(str::to_string)
            .unwrap_or_else(|| name.clone()),
        MagicEdit::Grade { key, .. } => grade_label(lang, *key).to_string(),
        MagicEdit::Transition { transition, .. } => {
            transition_label(lang, transition.kind).to_string()
        }
        MagicEdit::SetSpeed { speed, .. } => crate::tf!(tr(lang, Key::MagicLineLabelSpeed), *speed),
        MagicEdit::SetSpeedRamp { ramp, .. } => tr(
            lang,
            if ramp.is_some() {
                Key::MagicLineLabelSpeedRamp
            } else {
                Key::MagicLineLabelNoSpeedRamp
            },
        )
        .to_string(),
        MagicEdit::SetFrame { .. } => tr(lang, Key::MagicLineLabelFrame).to_string(),
        MagicEdit::SetFreeze { on, .. } => tr(
            lang,
            if *on {
                Key::MagicLineLabelFreeze
            } else {
                Key::MagicLineLabelUnfreeze
            },
        )
        .to_string(),
        MagicEdit::SetMute { muted, .. } => tr(
            lang,
            if *muted {
                Key::MagicLineLabelMute
            } else {
                Key::MagicLineLabelUnmute
            },
        )
        .to_string(),
        MagicEdit::SetLoudness { .. } => tr(lang, Key::MagicLineLabelLoudness).to_string(),
        MagicEdit::AddMarker { .. } => tr(lang, Key::MagicLineLabelMarker).to_string(),
        MagicEdit::SetZoom { .. } => tr(lang, Key::MagicLineLabelZoom).to_string(),
        MagicEdit::ClearZoom { .. } => tr(lang, Key::MagicLineLabelZoomOff).to_string(),
        MagicEdit::SetInOut { .. } => tr(lang, Key::MagicLineLabelInOut).to_string(),
        MagicEdit::AddTrack { kind, .. } => tr(
            lang,
            match kind {
                editroom_project::TrackKind::Video => Key::MagicLineLabelAddVideoTrack,
                editroom_project::TrackKind::Audio => Key::MagicLineLabelAddAudioTrack,
            },
        )
        .to_string(),
        MagicEdit::Relayout { label, .. } => {
            // The planner tags a relayout "Move" (or leaves it empty); any
            // other label is data and passes through as stored.
            if label.is_empty() || label == "Move" {
                tr(lang, Key::MagicLineLabelMove).to_string()
            } else {
                label.clone()
            }
        }
    }
}

/// One edit described in the app language: action, target and parameters.
/// Mirrors `editroom_magic::describe_edit` field for field.
pub(crate) fn describe(lang: Lang, edit: &MagicEdit, project: Option<&Project>) -> String {
    match edit {
        MagicEdit::Place { clips, .. } => {
            let parts: Vec<String> = clips
                .iter()
                .map(|clip| placed_clip_label(lang, project, clip))
                .collect();
            let template = tr_plural(
                lang,
                Key::MagicLinePlaceOne,
                Key::MagicLinePlaceOther,
                clips.len(),
            );
            crate::tf!(template, clips.len(), parts.join("; "))
        }
        MagicEdit::TrimHead { clips, to, .. } => crate::tf!(
            tr(lang, Key::MagicLineTrimHead),
            clips_label(lang, project, clips),
            fmt_seconds(*to)
        ),
        MagicEdit::TrimTail { clips, to, .. } => crate::tf!(
            tr(lang, Key::MagicLineTrimTail),
            clips_label(lang, project, clips),
            fmt_seconds(*to)
        ),
        MagicEdit::Move {
            clips,
            from,
            to,
            tracks,
        } => {
            let mut text = crate::tf!(
                tr(lang, Key::MagicLineMove),
                clips_label(lang, project, clips),
                fmt_seconds(*from),
                fmt_seconds(*to)
            );
            if !tracks.is_empty() {
                text.push(' ');
                text.push_str(&crate::tf!(
                    tr_plural(
                        lang,
                        Key::MagicLineMoveTrackChangeOne,
                        Key::MagicLineMoveTrackChangeOther,
                        tracks.len()
                    ),
                    tracks.len()
                ));
            }
            text
        }
        MagicEdit::Blade { clips, at, .. } => crate::tf!(
            tr(lang, Key::MagicLineBlade),
            clips_label(lang, project, clips),
            fmt_seconds(*at)
        ),
        MagicEdit::Remove { clips, ripple } => crate::tf!(
            tr(lang, Key::MagicLineDelete),
            clips_label(lang, project, clips),
            if *ripple {
                tr(lang, Key::MagicLineRipple)
            } else {
                tr(lang, Key::MagicLineLeaveGap)
            }
        ),
        MagicEdit::Type { clip, text } => crate::tf!(
            tr(lang, Key::MagicLineType),
            text,
            clip_label(lang, project, *clip)
        ),
        MagicEdit::Gain { clip, to, .. } => crate::tf!(
            tr(lang, Key::MagicLineGain),
            clip_label(lang, project, *clip),
            *to
        ),
        MagicEdit::FadeIn { clip, to } => crate::tf!(
            tr(lang, Key::MagicLineFadeIn),
            clip_label(lang, project, *clip),
            fmt_seconds(*to)
        ),
        MagicEdit::FadeOut { clip, to } => crate::tf!(
            tr(lang, Key::MagicLineFadeOut),
            clip_label(lang, project, *clip),
            fmt_seconds(*to)
        ),
        MagicEdit::Look { clip, name } => {
            let target = clip_label(lang, project, *clip);
            if name.is_empty() || name.eq_ignore_ascii_case("none") {
                crate::tf!(tr(lang, Key::MagicLineLookOff), target)
            } else {
                let shown = look_name_for(lang, name).unwrap_or(name.as_str());
                crate::tf!(tr(lang, Key::MagicLineLookSet), target, shown)
            }
        }
        MagicEdit::Grade { clip, key, to } => crate::tf!(
            tr(lang, Key::MagicLineGrade),
            grade_label(lang, *key),
            clip_label(lang, project, *clip),
            *to
        ),
        MagicEdit::Transition { clip, transition } => crate::tf!(
            tr(lang, Key::MagicLineTransition),
            transition_label(lang, transition.kind),
            fmt_seconds(transition.duration),
            clip_label(lang, project, *clip)
        ),
        MagicEdit::SetSpeed { clips, speed } => crate::tf!(
            tr(lang, Key::MagicLineSetSpeed),
            clips_label(lang, project, clips),
            *speed
        ),
        MagicEdit::SetSpeedRamp { clips, ramp } => crate::tf!(
            tr(
                lang,
                if ramp.is_some() {
                    Key::MagicLineSetSpeedRamp
                } else {
                    Key::MagicLineClearSpeedRamp
                }
            ),
            clips_label(lang, project, clips)
        ),
        MagicEdit::SetFrame { width, height } => {
            crate::tf!(tr(lang, Key::MagicLineSetFrame), *width, *height)
        }
        MagicEdit::SetFreeze { clip, on } => crate::tf!(
            tr(
                lang,
                if *on {
                    Key::MagicLineFreeze
                } else {
                    Key::MagicLineUnfreeze
                }
            ),
            clip_label(lang, project, *clip)
        ),
        MagicEdit::SetMute { target, muted } => {
            let target = match target {
                MuteTarget::Clip { clip } => clip_label(lang, project, *clip),
                MuteTarget::Track { track } => track_label(lang, project, *track),
            };
            crate::tf!(
                tr(
                    lang,
                    if *muted {
                        Key::MagicLineMute
                    } else {
                        Key::MagicLineUnmute
                    }
                ),
                target
            )
        }
        MagicEdit::SetLoudness {
            target_lufs,
            true_peak_db,
        } => crate::tf!(
            tr(lang, Key::MagicLineLoudness),
            *target_lufs,
            *true_peak_db
        ),
        MagicEdit::AddMarker { time, name } => {
            crate::tf!(tr(lang, Key::MagicLineAddMarker), name, fmt_seconds(*time))
        }
        MagicEdit::SetZoom {
            clips,
            scale,
            mode,
            smooth,
        } => {
            let linear = if *smooth {
                String::new()
            } else {
                format!(" {}", tr(lang, Key::MagicLineZoomLinear))
            };
            crate::tf!(
                tr(lang, Key::MagicLineZoom),
                zoom_mode_label(lang, *mode),
                *scale,
                linear,
                clips_label(lang, project, clips)
            )
        }
        MagicEdit::ClearZoom { clips } => {
            crate::tf!(
                tr(lang, Key::MagicLineZoomOff),
                clips_label(lang, project, clips)
            )
        }
        MagicEdit::SetInOut {
            in_point,
            out_point,
        } => match (in_point, out_point) {
            (None, None) => tr(lang, Key::MagicLineInOutClear).to_string(),
            (inn, out) => crate::tf!(
                tr(lang, Key::MagicLineInOutSet),
                inn.map(fmt_seconds)
                    .unwrap_or_else(|| tr(lang, Key::MagicLineNone).to_string()),
                out.map(fmt_seconds)
                    .unwrap_or_else(|| tr(lang, Key::MagicLineNone).to_string())
            ),
        },
        MagicEdit::AddTrack { kind, track } => {
            let kind = match kind {
                editroom_project::TrackKind::Video => tr(lang, Key::MagicLineKindVideo),
                editroom_project::TrackKind::Audio => tr(lang, Key::MagicLineKindAudio),
            };
            crate::tf!(tr(lang, Key::MagicLineAddTrack), kind, short_id(*track))
        }
        MagicEdit::Relayout { items, .. } => {
            let parts: Vec<String> = items
                .iter()
                .map(|item| {
                    crate::tf!(
                        tr(lang, Key::MagicLineRelayoutItem),
                        clips_label(lang, project, &item.clips),
                        fmt_seconds(item.start)
                    )
                })
                .collect();
            let template = tr_plural(
                lang,
                Key::MagicLineRelayoutOne,
                Key::MagicLineRelayoutOther,
                items.len(),
            );
            crate::tf!(template, items.len(), parts.join("; "))
        }
    }
}

/// The Magic panel's preview lines: ` 1. [label] description` per plan step,
/// in the app language.
pub(crate) fn describe_plan(
    lang: Lang,
    plan: &MagicPlan,
    project: Option<&Project>,
) -> Vec<String> {
    plan.steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            format!(
                "{:>2}. [{}] {}",
                index + 1,
                edit_label(lang, &step.edit),
                describe(lang, &step.edit, project)
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_magic::SpeedRamp;
    use editroom_magic::ir::RelayoutItem;
    use editroom_project::TrackKind;

    fn sample_project() -> (Project, ClipId, ClipId, editroom_project::TrackId) {
        let mut project = Project::new(1920, 1080, 30.0);
        let video_track = project.video_tracks[0].id;
        let audio_track = project.audio_tracks[0].id;
        let video = Clip {
            id: ClipId::from_u128(1),
            track_id: video_track,
            kind: ClipKind::Video,
            duration: 2.0,
            ..Clip::default()
        };
        let audio = Clip {
            id: ClipId::from_u128(2),
            track_id: audio_track,
            kind: ClipKind::Audio,
            duration: 2.0,
            ..Clip::default()
        };
        project.clips.push(video);
        project.clips.push(audio);
        (
            project,
            ClipId::from_u128(1),
            ClipId::from_u128(2),
            video_track,
        )
    }

    fn all_variants(
        clip: ClipId,
        audio_clip: ClipId,
        video_track: editroom_project::TrackId,
    ) -> Vec<MagicEdit> {
        let placed = Clip {
            id: ClipId::from_u128(3),
            track_id: video_track,
            kind: ClipKind::Text,
            start: 1.0,
            duration: 1.5,
            ..Clip::default()
        };
        vec![
            MagicEdit::Place {
                clips: vec![placed],
                asset: None,
            },
            MagicEdit::TrimHead {
                clips: vec![clip],
                from: 0.0,
                to: 1.0,
            },
            MagicEdit::TrimTail {
                clips: vec![clip],
                from: 0.0,
                to: 1.0,
            },
            MagicEdit::Move {
                clips: vec![clip],
                from: 0.0,
                to: 1.0,
                tracks: Default::default(),
            },
            MagicEdit::Blade {
                clips: vec![clip],
                at: 1.0,
                pieces: Default::default(),
                link: None,
            },
            MagicEdit::Remove {
                clips: vec![clip],
                ripple: true,
            },
            MagicEdit::Type {
                clip,
                text: "Hello".into(),
            },
            MagicEdit::Gain {
                clip: audio_clip,
                from: 0.0,
                to: -3.0,
            },
            MagicEdit::FadeIn {
                clip: audio_clip,
                to: 0.5,
            },
            MagicEdit::FadeOut {
                clip: audio_clip,
                to: 0.5,
            },
            MagicEdit::Look {
                clip,
                name: "Warm film".into(),
            },
            MagicEdit::Grade {
                clip,
                key: MagicGradeKey::Exposure,
                to: 0.5,
            },
            MagicEdit::Transition {
                clip,
                transition: editroom_magic::MagicTransition::dissolve(0.5),
            },
            MagicEdit::SetSpeed {
                clips: vec![clip],
                speed: 2.0,
            },
            MagicEdit::SetSpeedRamp {
                clips: vec![clip],
                ramp: Some(SpeedRamp {
                    in_from: 0.0,
                    in_to: 0.5,
                    out_from: 1.5,
                    out_to: 2.0,
                    start_speed: 1.0,
                    end_speed: 2.0,
                }),
            },
            MagicEdit::SetFrame {
                width: 1080,
                height: 1920,
            },
            MagicEdit::SetFreeze { clip, on: true },
            MagicEdit::SetMute {
                target: MuteTarget::Track { track: video_track },
                muted: true,
            },
            MagicEdit::SetLoudness {
                target_lufs: -14.0,
                true_peak_db: -1.0,
            },
            MagicEdit::AddMarker {
                time: 1.0,
                name: "Intro".into(),
            },
            MagicEdit::SetZoom {
                clips: vec![clip],
                scale: 2.0,
                mode: ZoomMode::In,
                smooth: true,
            },
            MagicEdit::ClearZoom { clips: vec![clip] },
            MagicEdit::SetInOut {
                in_point: Some(0.0),
                out_point: Some(1.0),
            },
            MagicEdit::AddTrack {
                kind: TrackKind::Audio,
                track: editroom_project::TrackId::from_u128(9),
            },
            MagicEdit::Relayout {
                items: vec![RelayoutItem {
                    clips: vec![clip],
                    start: 2.0,
                }],
                label: String::new(),
            },
        ]
    }

    #[test]
    fn every_magic_edit_variant_has_a_description_in_all_four_languages() {
        let (project, clip, audio_clip, track) = sample_project();
        let edits = all_variants(clip, audio_clip, track);
        assert_eq!(edits.len(), 25, "every MagicEdit variant is covered");
        for edit in &edits {
            for lang in Lang::ALL {
                let line = describe(lang, edit, Some(&project));
                assert!(!line.trim().is_empty(), "{lang:?} {edit:?}");
                assert!(!line.contains('{'), "unfilled placeholder: {lang:?} {line}");
                assert!(!line.contains('}'), "unfilled placeholder: {lang:?} {line}");
                let label = edit_label(lang, edit);
                assert!(!label.trim().is_empty(), "{lang:?} label {edit:?}");
            }
        }
    }

    #[test]
    fn descriptions_are_actually_localized_and_keep_the_format() {
        let (project, clip, audio_clip, track) = sample_project();
        let edits = all_variants(clip, audio_clip, track);
        for edit in &edits {
            let en = describe(Lang::En, edit, Some(&project));
            for lang in [Lang::ZhHans, Lang::ZhHant, Lang::Ja] {
                let other = describe(lang, edit, Some(&project));
                assert_ne!(en, other, "{lang:?} kept the English text: {en}");
            }
        }
        // Spot checks against the English `describe_edit` wording.
        let (project, clip, audio_clip, track) = sample_project();
        let edits = all_variants(clip, audio_clip, track);
        let en_all: Vec<String> = edits
            .iter()
            .map(|edit| describe(Lang::En, edit, Some(&project)))
            .collect();
        assert!(en_all[0].starts_with("Place 1 clip: text title on V1 from 1s for 1.5s"));
        assert!(en_all[1].starts_with("Trim head of "));
        assert!(en_all[4].contains(" at 1s"));
        assert!(en_all[6].starts_with("Type \"Hello\" into title "));
        assert!(en_all[7].ends_with("to -3.0 dB"));
        assert!(
            en_all[10]
                == format!(
                    "Give {} the Warm film look",
                    clip_label(Lang::En, Some(&project), clip)
                )
        );
        assert!(
            en_all[11].starts_with("Set Exposure of "),
            "the Magic preview names the grade control: {}",
            en_all[11]
        );
        assert!(en_all[11].ends_with("to 0.50"));
        // Saturation/Temperature keep the `editroom_magic` wording in English
        // (the inspector's "Saturate"/"Temp" short labels stay unchanged).
        let sat = MagicEdit::Grade {
            clip,
            key: MagicGradeKey::Saturation,
            to: 0.5,
        };
        let temp = MagicEdit::Grade {
            clip,
            key: MagicGradeKey::Temperature,
            to: 0.5,
        };
        assert!(
            describe(Lang::En, &sat, Some(&project)).starts_with("Set Saturation of "),
            "{}",
            describe(Lang::En, &sat, Some(&project))
        );
        assert!(
            describe(Lang::En, &temp, Some(&project)).starts_with("Set Temperature of "),
            "{}",
            describe(Lang::En, &temp, Some(&project))
        );
        assert_eq!(edit_label(Lang::En, &sat), "Saturation");
        assert_eq!(edit_label(Lang::En, &temp), "Temperature");
        assert!(en_all[12].contains("Add Dissolve (0.5s) into "));
        assert!(
            en_all[14]
                == format!(
                    "Set speed ramp on {}",
                    clip_label(Lang::En, Some(&project), clip)
                )
        );
        assert_eq!(en_all[15], "Set frame to 1080×1920");
        assert!(en_all[16].starts_with("Freeze "));
        assert!(en_all[17].starts_with("Mute V1"));
        assert_eq!(en_all[18], "Set loudness target to -14.0 LUFS, -1.0 dBTP");
        assert_eq!(en_all[19], "Add marker \"Intro\" at 1s");
        assert!(en_all[20].starts_with("Zoom In ×2 on "));
        assert_eq!(en_all[22], "Set in/out to 0s / 1s");
        assert!(en_all[23].starts_with("Add audio track "));
        assert!(en_all[24].starts_with("Relayout 1 group: "));
        // Chinese / Japanese spot checks.
        let ja = describe(Lang::Ja, &edits[15], Some(&project));
        assert_eq!(ja, "フレームサイズを 1080×1920 に設定");
        let zh = describe(Lang::ZhHans, &edits[19], Some(&project));
        assert_eq!(zh, "添加标记 \"Intro\"，位置 1s");
        let hant = describe(Lang::ZhHant, &edits[23], Some(&project));
        assert!(hant.starts_with("加入 音訊 軌道 "), "{hant}");
        // Grade labels exist in all four languages.
        for lang in Lang::ALL {
            let label = grade_label(lang, MagicGradeKey::Temperature);
            assert!(!label.is_empty(), "{lang:?}");
        }
        assert_eq!(
            grade_label(Lang::En, MagicGradeKey::Saturation),
            "Saturation"
        );
        assert_eq!(
            grade_label(Lang::En, MagicGradeKey::Temperature),
            "Temperature"
        );
        // Japanese zoom sentence and placed-clip wording.
        let ja_zoom = describe(Lang::Ja, &edits[20], Some(&project));
        assert!(ja_zoom.starts_with("ズームイン ×2："), "{ja_zoom}");
        let ja_place = describe(Lang::Ja, &edits[0], Some(&project));
        assert!(ja_place.contains("1s から 1.5s の長さで配置"), "{ja_place}");
    }

    #[test]
    fn plan_lines_are_numbered_and_labeled_in_the_requested_language() {
        let (project, _clip, _audio_clip, _track) = sample_project();
        let plan = editroom_magic::draft::plan_from_edits(
            &project,
            vec![
                MagicEdit::SetFrame {
                    width: 1080,
                    height: 1920,
                },
                MagicEdit::AddMarker {
                    time: 1.0,
                    name: "Mark".into(),
                },
            ],
        )
        .expect("plan");
        for lang in Lang::ALL {
            let lines = describe_plan(lang, &plan, Some(&project));
            assert_eq!(lines.len(), 2);
            assert!(lines[0].starts_with(" 1. ["), "{:?}", lines[0]);
            assert!(lines[1].starts_with(" 2. ["), "{:?}", lines[1]);
        }
        let ja = describe_plan(Lang::Ja, &plan, Some(&project));
        assert!(
            ja[0].contains("フレームサイズを 1080×1920 に設定"),
            "{:?}",
            ja[0]
        );
        assert!(
            ja[1].contains("マーカー「Mark」を 1s に追加"),
            "{:?}",
            ja[1]
        );
    }
}

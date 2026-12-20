//! FCPXML 1.10 export: a line-by-line port of the original
//! `Engine/FCPXMLExporter.swift` (484 lines).
//!
//! Final Cut Pro and DaVinci Resolve read the result; it references the
//! original media files on disk instead of rendering anything. The document
//! structure, attribute order, formatting, ID allocation, rational timing and
//! quirks follow the Swift implementation exactly so the two produce the
//! same XML for the same project.
//!
//! [`generate`] builds the document string; [`export_fcpxml`] writes it to
//! disk atomically.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::Project;
use crate::model::{Clip, ClipKind, Marker, MediaAsset, MediaKind, Track};
use crate::transition::Transition;

/// Generates the complete FCPXML 1.10 document for `project`.
///
/// `title` names the library event and the project; empty means "Untitled"
/// (the original `FCPXMLExporter.generate`).
pub fn generate(project: &Project, title: &str) -> String {
    let seq_name = if title.is_empty() { "Untitled" } else { title };
    let seq_fd = Rational::frame_duration(project.fps);
    let total_duration = project.duration().max(seq_fd.seconds());
    let total_frames = ((total_duration / seq_fd.seconds()).round() as i128).max(1);
    let seq_duration = Rational::new(total_frames * seq_fd.num, seq_fd.den);

    // Identify linked video+audio pairs that share identical timing/asset so
    // they export as a single synced `<asset-clip>` instead of playing double
    // audio.
    let mut linked_audio_by_video: HashMap<Uuid, &Clip> = HashMap::new();
    let mut consumed_audio_ids: HashSet<Uuid> = HashSet::new();
    let audio_clips: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|clip| clip.kind == ClipKind::Audio)
        .collect();
    for v in project.clips.iter().filter(|c| c.kind == ClipKind::Video) {
        let (Some(link), Some(asset_id)) = (v.link_id, v.asset_id) else {
            continue;
        };
        let found = audio_clips.iter().copied().find(|a| {
            a.link_id == Some(link)
                && a.asset_id == Some(asset_id)
                && !consumed_audio_ids.contains(&a.id)
                && (a.start - v.start).abs() < 1e-4
                && (a.duration - v.duration).abs() < 1e-4
                && (a.source_start - v.source_start).abs() < 1e-4
                && (a.speed - v.speed).abs() < 1e-4
                && a.plays_backwards() == v.plays_backwards()
                && !a.is_freeze()
                && !v.is_freeze()
        });
        if let Some(a) = found {
            linked_audio_by_video.insert(v.id, a);
            consumed_audio_ids.insert(a.id);
        }
    }

    // Track lookup helpers.
    let video_track_index: HashMap<Uuid, usize> = project
        .video_tracks
        .iter()
        .enumerate()
        .map(|(index, track)| (track.id, index))
        .collect();
    let audio_track_index: HashMap<Uuid, usize> = project
        .audio_tracks
        .iter()
        .enumerate()
        .map(|(index, track)| (track.id, index))
        .collect();
    let video_track_by_id: HashMap<Uuid, &Track> = project
        .video_tracks
        .iter()
        .map(|track| (track.id, track))
        .collect();
    let audio_track_by_id: HashMap<Uuid, &Track> = project
        .audio_tracks
        .iter()
        .map(|track| (track.id, track))
        .collect();

    // Collect used resources. r1 is the sequence format.
    let mut next_resource_id = 2u32;
    let mut alloc_id = || {
        let id = format!("r{next_resource_id}");
        next_resource_id += 1;
        id
    };

    let mut asset_resource_id: HashMap<Uuid, String> = HashMap::new();
    let mut asset_format_id: HashMap<Uuid, String> = HashMap::new();
    let mut used_assets: Vec<&MediaAsset> = Vec::new();
    let used_asset_ids: HashSet<Uuid> = project
        .clips
        .iter()
        .filter_map(|clip| clip.asset_id)
        .collect();
    for asset in &project.assets {
        if !used_asset_ids.contains(&asset.id) {
            continue;
        }
        used_assets.push(asset);
        if matches!(asset.kind, MediaKind::Video | MediaKind::Image) {
            if asset.width == i64::from(project.width)
                && asset.height == i64::from(project.height)
                && (asset.fps - project.fps).abs() < 0.05
            {
                asset_format_id.insert(asset.id, "r1".to_string());
            } else {
                let id = alloc_id();
                asset_format_id.insert(asset.id, id);
            }
        }
        let id = alloc_id();
        asset_resource_id.insert(asset.id, id);
    }

    let needs_dissolve = project
        .clips
        .iter()
        .any(|clip| clip.transition_in.is_some());
    let needs_title = project.clips.iter().any(|clip| clip.kind == ClipKind::Text);
    let needs_solid = project
        .clips
        .iter()
        .any(|clip| clip.kind == ClipKind::Solid);
    let dissolve_id = if needs_dissolve {
        Some(alloc_id())
    } else {
        None
    };
    let title_id = if needs_title { Some(alloc_id()) } else { None };
    let solid_id = if needs_solid { Some(alloc_id()) } else { None };

    // Partition clips: V1 forms the primary storyline (`<spine>`); V2+
    // become positive lanes (+1, +2...), standalone A1/A2+ clips become
    // negative lanes (-1, -2...).
    let v1_id = project.video_tracks.first().map(|track| track.id);
    let mut v1_clips: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|clip| clip.kind != ClipKind::Audio && Some(clip.track_id) == v1_id)
        .collect();
    v1_clips.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut connected_clips: Vec<(&Clip, i32)> = Vec::new();
    for clip in &project.clips {
        if clip.kind == ClipKind::Audio {
            if consumed_audio_ids.contains(&clip.id) {
                continue;
            }
            let idx = audio_track_index.get(&clip.track_id).copied().unwrap_or(0) as i32;
            connected_clips.push((clip, -(idx + 1)));
        } else if Some(clip.track_id) != v1_id {
            let idx = video_track_index.get(&clip.track_id).copied().unwrap_or(1) as i32;
            connected_clips.push((clip, idx.max(1)));
        }
    }
    connected_clips.sort_by(|(a, lane_a), (b, lane_b)| {
        if (a.start - b.start).abs() > 1e-6 {
            a.start
                .partial_cmp(&b.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        } else {
            lane_a.cmp(lane_b)
        }
    });

    // Build primary storyline items (clips + gaps covering 0 ... seqDuration).
    struct SpineSegment<'a> {
        offset: Rational,
        duration: Rational,
        clip: Option<&'a Clip>,
        transition_in: Option<&'a Transition>,
        children: Vec<(&'a Clip, i32)>,
        markers: Vec<&'a Marker>,
    }

    let mut segments: Vec<SpineSegment> = Vec::new();
    let mut cursor = Rational::new(0, seq_fd.den);
    for clip in &v1_clips {
        let start = snap(clip.start, seq_fd);
        let end = Rational::new(start.num + seq_fd.num, seq_fd.den).max(snap(clip.end(), seq_fd));
        if start > cursor {
            segments.push(SpineSegment {
                offset: cursor,
                duration: start.sub(cursor),
                clip: None,
                transition_in: None,
                children: Vec::new(),
                markers: Vec::new(),
            });
            cursor = start;
        }
        let actual_start = start.max(cursor);
        let dur = seq_fd.max(end.sub(actual_start));
        let trans = if clip.transition_in.is_some()
            && segments
                .last()
                .is_some_and(|segment| segment.clip.is_some())
        {
            clip.transition_in.as_ref()
        } else {
            None
        };
        segments.push(SpineSegment {
            offset: actual_start,
            duration: dur,
            clip: Some(clip),
            transition_in: trans,
            children: Vec::new(),
            markers: Vec::new(),
        });
        cursor = actual_start.add(dur);
    }
    if cursor < seq_duration {
        segments.push(SpineSegment {
            offset: cursor,
            duration: seq_duration.sub(cursor),
            clip: None,
            transition_in: None,
            children: Vec::new(),
            markers: Vec::new(),
        });
    }
    if segments.is_empty() {
        segments.push(SpineSegment {
            offset: Rational::new(0, seq_fd.den),
            duration: seq_duration,
            clip: None,
            transition_in: None,
            children: Vec::new(),
            markers: Vec::new(),
        });
    }

    // Attach connected clips to the spine segment that spans their start time.
    for (clip, lane) in connected_clips {
        let t = snap(clip.start, seq_fd);
        let idx = segments
            .iter()
            .rposition(|segment| segment.offset <= t)
            .unwrap_or(0);
        segments[idx].children.push((clip, lane));
    }

    // Attach timeline markers to the spine segment spanning each marker's time.
    let mut markers: Vec<&Marker> = project.markers().iter().collect();
    markers.sort_by(|a, b| {
        a.time
            .partial_cmp(&b.time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for marker in markers {
        let t = snap(marker.time, seq_fd);
        let idx = segments
            .iter()
            .rposition(|segment| segment.offset <= t)
            .unwrap_or(0);
        segments[idx].markers.push(marker);
    }

    let ctx = EmitContext {
        project,
        seq_fd,
        linked_audio_by_video: &linked_audio_by_video,
        audio_track_by_id: &audio_track_by_id,
        video_track_by_id: &video_track_by_id,
        asset_resource_id: &asset_resource_id,
        asset_format_id: &asset_format_id,
        title_id: &title_id,
        solid_id: &solid_id,
    };

    // Assemble the XML document.
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<!DOCTYPE fcpxml>\n");
    xml.push_str("<fcpxml version=\"1.10\">\n");
    xml.push_str("    <resources>\n");
    let color_space = if project.hdr == Some(true) {
        "9-18-9 (Rec. 2020 HLG)"
    } else {
        "1-1-1 (Rec. 709)"
    };
    xml.push_str(&format!(
        "        <format id=\"r1\" name=\"FFVideoFormat{}p{}\" frameDuration=\"{}\" width=\"{}\" height=\"{}\" colorSpace=\"{}\"/>\n",
        project.height,
        fmt_fps(project.fps),
        seq_fd.fcpxml(),
        project.width,
        project.height,
        color_space
    ));

    // Additional asset formats (when differing from the sequence format).
    for asset in &used_assets {
        let Some(fid) = asset_format_id.get(&asset.id) else {
            continue;
        };
        if fid == "r1" {
            continue;
        }
        let fd = Rational::frame_duration(if asset.fps > 0.0 {
            asset.fps
        } else {
            project.fps
        });
        let w = asset.width.max(2);
        let h = asset.height.max(2);
        xml.push_str(&format!(
            "        <format id=\"{fid}\" frameDuration=\"{}\" width=\"{w}\" height=\"{h}\"/>\n",
            fd.fcpxml()
        ));
    }

    // Media assets.
    for asset in &used_assets {
        let Some(rid) = asset_resource_id.get(&asset.id) else {
            continue;
        };
        let file_path = if Path::new(&asset.path).exists() {
            asset.path.clone()
        } else {
            asset.url().to_string()
        };
        let src = xml_escape(&file_url_string(&file_path));
        let name = xml_escape(&asset.name);
        let dur = if asset.kind == MediaKind::Image {
            Rational::new(0, seq_fd.den)
        } else {
            snap(asset.duration.max(seq_fd.seconds()), seq_fd)
        };
        let has_video = matches!(asset.kind, MediaKind::Video | MediaKind::Image);
        let has_audio = asset.kind == MediaKind::Audio || asset.has_audio;
        let mut attrs = format!(
            "id=\"{rid}\" name=\"{name}\" start=\"0s\" duration=\"{}\"",
            dur.fcpxml()
        );
        if has_video {
            attrs.push_str(" hasVideo=\"1\"");
            if let Some(fid) = asset_format_id.get(&asset.id) {
                attrs.push_str(&format!(" format=\"{fid}\""));
            }
        }
        if has_audio {
            attrs.push_str(
                " hasAudio=\"1\" audioSources=\"1\" audioChannels=\"2\" audioRate=\"48000\"",
            );
        }
        xml.push_str(&format!("        <asset {attrs}>\n"));
        xml.push_str(&format!(
            "            <media-rep kind=\"original-media\" src=\"{src}\"/>\n"
        ));
        xml.push_str("        </asset>\n");
    }

    // Built-in FCP effects referenced by transitions, titles, or solids.
    if let Some(id) = &dissolve_id {
        xml.push_str(&format!(
            "        <effect id=\"{id}\" name=\"Cross Dissolve\" uid=\"FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265\"/>\n"
        ));
    }
    if let Some(id) = &title_id {
        xml.push_str(&format!(
            "        <effect id=\"{id}\" name=\"Basic Title\" uid=\".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti\"/>\n"
        ));
    }
    if let Some(id) = &solid_id {
        xml.push_str(&format!(
            "        <effect id=\"{id}\" name=\"Custom\" uid=\".../Generators.localized/Solids.localized/Custom.localized/Custom.motn\"/>\n"
        ));
    }

    xml.push_str("    </resources>\n");
    xml.push_str("    <library>\n");
    xml.push_str(&format!(
        "        <event name=\"{}\">\n",
        xml_escape(seq_name)
    ));
    xml.push_str(&format!(
        "            <project name=\"{}\">\n",
        xml_escape(seq_name)
    ));
    xml.push_str(&format!(
        "                <sequence format=\"r1\" duration=\"{}\" tcStart=\"0s\" tcFormat=\"NDF\" audioLayout=\"stereo\" audioRate=\"48k\">\n",
        seq_duration.fcpxml()
    ));
    xml.push_str("                    <spine>\n");

    for seg in &segments {
        // Optional transition before this clip.
        if let Some(trans) = seg.transition_in
            && let Some(did) = &dissolve_id
        {
            let t_dur = seq_fd.max(snap(trans.duration, seq_fd));
            let half = Rational::new(t_dur.num / 2, t_dur.den);
            let t_off = Rational::new(0, seq_fd.den).max(seg.offset.sub(half));
            xml.push_str(&format!(
                "                        <transition name=\"Cross Dissolve\" offset=\"{}\" duration=\"{}\">\n",
                t_off.fcpxml(),
                t_dur.fcpxml()
            ));
            xml.push_str(&format!(
                "                            <filter-video ref=\"{did}\" name=\"Cross Dissolve\"/>\n"
            ));
            xml.push_str("                        </transition>\n");
        }

        // Build nested children (connected clips + markers) anchored to this
        // segment's local start.
        let seg_local_start = match seg.clip {
            Some(c) if c.kind == ClipKind::Video && !c.is_freeze() => snap(c.source_start, seq_fd),
            _ => Rational::new(0, seq_fd.den),
        };

        let mut nested = String::new();
        for (child_clip, lane) in &seg.children {
            let rel_offset = seg_local_start.add(snap(child_clip.start, seq_fd).sub(seg.offset));
            let child_dur = seq_fd.max(snap(child_clip.duration, seq_fd));
            nested.push_str(&ctx.emit_clip(
                child_clip,
                rel_offset,
                child_dur,
                Some(*lane),
                "",
                "                            ",
            ));
        }
        for marker in &seg.markers {
            let m_start = seg_local_start.add(snap(marker.time, seq_fd).sub(seg.offset));
            let label = if marker.name.is_empty() {
                "Marker"
            } else {
                &marker.name
            };
            nested.push_str(&format!(
                "                            <marker start=\"{}\" duration=\"{}\" value=\"{}\"/>\n",
                m_start.fcpxml(),
                seq_fd.fcpxml(),
                xml_escape(label)
            ));
        }

        if let Some(clip) = seg.clip {
            xml.push_str(&ctx.emit_clip(
                clip,
                seg.offset,
                seg.duration,
                None,
                &nested,
                "                        ",
            ));
        } else if nested.is_empty() {
            xml.push_str(&format!(
                "                        <gap name=\"Gap\" offset=\"{}\" duration=\"{}\" start=\"0s\"/>\n",
                seg.offset.fcpxml(),
                seg.duration.fcpxml()
            ));
        } else {
            xml.push_str(&format!(
                "                        <gap name=\"Gap\" offset=\"{}\" duration=\"{}\" start=\"0s\">\n",
                seg.offset.fcpxml(),
                seg.duration.fcpxml()
            ));
            xml.push_str(&nested);
            xml.push_str("                        </gap>\n");
        }
    }

    xml.push_str("                    </spine>\n");
    xml.push_str("                </sequence>\n");
    xml.push_str("            </project>\n");
    xml.push_str("        </event>\n");
    xml.push_str("    </library>\n");
    xml.push_str("</fcpxml>\n");
    xml
}

/// Writes the project's timeline to `path` as UTF-8 FCPXML 1.10, atomically
/// (a temporary beside the target is renamed into place; a failure removes
/// it and leaves an existing target untouched).
pub fn export_fcpxml(project: &Project, title: &str, path: &Path) -> std::io::Result<()> {
    let xml = generate(project, title);
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let dir = parent.unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export.fcpxml".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = dir.join(format!(".{stem}.{}.{nanos}.tmp", std::process::id()));
    if let Err(error) = std::fs::write(&temp, xml.as_bytes()) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// What an emit needs that lives outside one clip.
struct EmitContext<'a> {
    project: &'a Project,
    seq_fd: Rational,
    linked_audio_by_video: &'a HashMap<Uuid, &'a Clip>,
    audio_track_by_id: &'a HashMap<Uuid, &'a Track>,
    video_track_by_id: &'a HashMap<Uuid, &'a Track>,
    asset_resource_id: &'a HashMap<Uuid, String>,
    asset_format_id: &'a HashMap<Uuid, String>,
    title_id: &'a Option<String>,
    solid_id: &'a Option<String>,
}

impl EmitContext<'_> {
    fn emit_clip(
        &self,
        clip: &Clip,
        offset: Rational,
        duration: Rational,
        lane: Option<i32>,
        nested_xml: &str,
        indent: &str,
    ) -> String {
        let lane_attr = lane
            .map(|lane| format!(" lane=\"{lane}\""))
            .unwrap_or_default();
        let enabled_attr: String = if clip.kind == ClipKind::Audio {
            let audible = self
                .audio_track_by_id
                .get(&clip.track_id)
                .map(|track| self.project.is_audible(track))
                .unwrap_or(true);
            if audible {
                String::new()
            } else {
                " enabled=\"0\"".to_string()
            }
        } else {
            let hidden = self
                .video_track_by_id
                .get(&clip.track_id)
                .is_some_and(|track| track.hidden);
            if hidden {
                " enabled=\"0\"".to_string()
            } else {
                String::new()
            }
        };

        // Visual transform + audio volume children.
        let mut inner = String::new();
        if clip.is_transformable()
            && let Some(tr) = &clip.transform
            && !tr.is_identity()
        {
            // FCPXML position is in percent of frame height (+X right,
            // +Y up); Editroom is fraction of frame width/height
            // (+X right, +Y down).
            let aspect = f64::from(self.project.width) / f64::from(self.project.height.max(1));
            let px = tr.x * 100.0 * aspect;
            let py = -tr.y * 100.0;
            inner.push_str(&format!(
                "{indent}    <adjust-transform position=\"{} {}\" scale=\"{} {}\"/>\n",
                fmt(px),
                fmt(py),
                fmt(tr.scale),
                fmt(tr.scale)
            ));
        }

        // Speed / freeze timeMap.
        if clip.is_freeze() || (clip.plays_source() && (clip.speed - 1.0).abs() > 1e-4) {
            let src_start = Rational::from_seconds(clip.source_start);
            let src_end = if clip.is_freeze() {
                src_start
            } else {
                Rational::from_seconds(clip.source_start + clip.duration * clip.speed)
            };
            inner.push_str(&format!("{indent}    <timeMap>\n"));
            inner.push_str(&format!(
                "{indent}        <timept time=\"0s\" value=\"{}\" interp=\"smooth2\"/>\n",
                src_start.fcpxml()
            ));
            inner.push_str(&format!(
                "{indent}        <timept time=\"{}\" value=\"{}\" interp=\"smooth2\"/>\n",
                duration.fcpxml(),
                src_end.fcpxml()
            ));
            inner.push_str(&format!("{indent}    </timeMap>\n"));
        }

        match clip.kind {
            ClipKind::Text => {
                let reference = self.title_id.as_deref().unwrap_or("rTitle");
                let id_text = clip.id.simple().to_string().to_uppercase();
                let style_id = format!("ts_{}", &id_text[..8]);
                let text = xml_escape(&clip.text.string);
                let font_name = if clip.text.font_name.is_empty() {
                    "Helvetica"
                } else {
                    &clip.text.font_name
                };
                let font = xml_escape(font_name);
                let size = fmt(clip.text.size);
                let col = format!(
                    "{} {} {} {}",
                    fmt(clip.text.color.r),
                    fmt(clip.text.color.g),
                    fmt(clip.text.color.b),
                    fmt(clip.text.color.a)
                );
                let bold_attr = if clip.text.bold { " bold=\"1\"" } else { "" };
                let mut out = format!(
                    "{indent}<title ref=\"{reference}\"{lane_attr} offset=\"{}\" name=\"{}\" duration=\"{}\" start=\"0s\"{enabled_attr}>\n",
                    offset.fcpxml(),
                    xml_escape(&clip.text.string),
                    duration.fcpxml()
                );
                out.push_str(&format!("{indent}    <text>\n"));
                out.push_str(&format!(
                    "{indent}        <text-style ref=\"{style_id}\">{text}</text-style>\n"
                ));
                out.push_str(&format!("{indent}    </text>\n"));
                out.push_str(&format!("{indent}    <text-style-def id=\"{style_id}\">\n"));
                out.push_str(&format!(
                    "{indent}        <text-style font=\"{font}\" fontSize=\"{size}\" fontColor=\"{col}\"{bold_attr} alignment=\"center\"/>\n"
                ));
                out.push_str(&format!("{indent}    </text-style-def>\n"));
                out.push_str(&inner);
                out.push_str(nested_xml);
                out.push_str(&format!("{indent}</title>\n"));
                out
            }
            ClipKind::Solid => {
                let reference = self.solid_id.as_deref().unwrap_or("rSolid");
                let col = format!(
                    "{} {} {} {}",
                    fmt(clip.color.r),
                    fmt(clip.color.g),
                    fmt(clip.color.b),
                    fmt(clip.color.a)
                );
                let mut out = format!(
                    "{indent}<video ref=\"{reference}\"{lane_attr} offset=\"{}\" name=\"Solid\" duration=\"{}\" start=\"0s\"{enabled_attr}>\n",
                    offset.fcpxml(),
                    duration.fcpxml()
                );
                out.push_str(&format!(
                    "{indent}    <param name=\"Color\" key=\"9999/999166631/999166633/5/999166635\" value=\"{col}\"/>\n"
                ));
                out.push_str(&inner);
                out.push_str(nested_xml);
                out.push_str(&format!("{indent}</video>\n"));
                out
            }
            ClipKind::Image => {
                let resolved = clip.asset_id.and_then(|id| {
                    let reference = self.asset_resource_id.get(&id)?;
                    let asset = self.project.asset(id)?;
                    Some((reference.as_str(), asset))
                });
                let Some((reference, asset)) = resolved else {
                    return format!(
                        "{indent}<gap offset=\"{}\" duration=\"{}\"/>\n",
                        offset.fcpxml(),
                        duration.fcpxml()
                    );
                };
                let name = xml_escape(&asset.name);
                if inner.is_empty() && nested_xml.is_empty() {
                    return format!(
                        "{indent}<video ref=\"{reference}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"0s\"{enabled_attr}/>\n",
                        offset.fcpxml(),
                        duration.fcpxml()
                    );
                }
                let mut out = format!(
                    "{indent}<video ref=\"{reference}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"0s\"{enabled_attr}>\n",
                    offset.fcpxml(),
                    duration.fcpxml()
                );
                out.push_str(&inner);
                out.push_str(nested_xml);
                out.push_str(&format!("{indent}</video>\n"));
                out
            }
            ClipKind::Video => {
                let resolved = clip.asset_id.and_then(|id| {
                    let reference = self.asset_resource_id.get(&id)?;
                    let asset = self.project.asset(id)?;
                    Some((reference.as_str(), asset))
                });
                let Some((reference, asset)) = resolved else {
                    return format!(
                        "{indent}<gap offset=\"{}\" duration=\"{}\"/>\n",
                        offset.fcpxml(),
                        duration.fcpxml()
                    );
                };
                let name = xml_escape(&asset.name);
                let src_start = if clip.is_freeze() {
                    Rational::new(0, self.seq_fd.den)
                } else {
                    snap(clip.source_start, self.seq_fd)
                };
                // If linked audio is bundled with this video clip, emit
                // `<asset-clip>` with the audio clip's gain. Otherwise
                // (audio detached/deleted/shifted), emit `<video>` so
                // FCP/Resolve don't play unlinked audio.
                let (tag, volume) = if let Some(linked) = self.linked_audio_by_video.get(&clip.id) {
                    let track = self.audio_track_by_id.get(&linked.track_id);
                    let audible = track
                        .map(|track| self.project.is_audible(track))
                        .unwrap_or(true);
                    let total_db = linked.gain_db + track.map(|track| track.gain_db).unwrap_or(0.0);
                    ("asset-clip", Some((total_db, !audible)))
                } else if !asset.has_audio {
                    ("asset-clip", None)
                } else {
                    ("video", None)
                };
                if let Some((gain_db, muted)) = volume {
                    append_volume(&mut inner, indent, gain_db, muted);
                }
                let format_attr = self
                    .asset_format_id
                    .get(&asset.id)
                    .map(|fid| format!(" format=\"{fid}\""))
                    .unwrap_or_default();
                if inner.is_empty() && nested_xml.is_empty() {
                    return format!(
                        "{indent}<{tag} ref=\"{reference}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"{}\"{format_attr}{enabled_attr}/>\n",
                        offset.fcpxml(),
                        duration.fcpxml(),
                        src_start.fcpxml()
                    );
                }
                let mut out = format!(
                    "{indent}<{tag} ref=\"{reference}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"{}\"{format_attr}{enabled_attr}>\n",
                    offset.fcpxml(),
                    duration.fcpxml(),
                    src_start.fcpxml()
                );
                out.push_str(&inner);
                out.push_str(nested_xml);
                out.push_str(&format!("{indent}</{tag}>\n"));
                out
            }
            ClipKind::Audio => {
                let resolved = clip.asset_id.and_then(|id| {
                    let reference = self.asset_resource_id.get(&id)?;
                    let asset = self.project.asset(id)?;
                    Some((reference.as_str(), asset))
                });
                let Some((reference, asset)) = resolved else {
                    return String::new();
                };
                let name = xml_escape(&asset.name);
                let src_start = snap(clip.source_start, self.seq_fd);
                let track = self.audio_track_by_id.get(&clip.track_id);
                let audible = track
                    .map(|track| self.project.is_audible(track))
                    .unwrap_or(true);
                let total_db = clip.gain_db + track.map(|track| track.gain_db).unwrap_or(0.0);
                append_volume(&mut inner, indent, total_db, !audible);
                // Use `<audio>` when extracting audio from a video file so it
                // doesn't show picture on an audio lane.
                let tag = if asset.kind == MediaKind::Audio {
                    "asset-clip"
                } else {
                    "audio"
                };
                let attrs = format!(
                    "ref=\"{reference}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"{}\" role=\"dialogue\"{enabled_attr}",
                    offset.fcpxml(),
                    duration.fcpxml(),
                    src_start.fcpxml()
                );
                if inner.is_empty() && nested_xml.is_empty() {
                    return format!("{indent}<{tag} {attrs}/>\n");
                }
                let mut out = format!("{indent}<{tag} {attrs}>\n");
                out.push_str(&inner);
                out.push_str(nested_xml);
                out.push_str(&format!("{indent}</{tag}>\n"));
                out
            }
        }
    }
}

fn append_volume(inner: &mut String, indent: &str, gain_db: f64, muted: bool) {
    if muted {
        inner.push_str(&format!("{indent}    <adjust-volume amount=\"-96dB\"/>\n"));
    } else if gain_db.abs() > 0.05 {
        inner.push_str(&format!(
            "{indent}    <adjust-volume amount=\"{}dB\"/>\n",
            fmt(gain_db)
        ));
    }
}

/// A frame boundary on the sequence's frame grid, as an exact rational time
/// (the original `FCPXMLExporter.snap`).
fn snap(seconds: f64, seq_fd: Rational) -> Rational {
    let frames = (seconds.max(0.0) / seq_fd.seconds()).round() as i128;
    Rational::new(frames * seq_fd.num, seq_fd.den)
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Formats a number for FCPXML attributes: rounded to 3 decimals, with
/// trailing zeros and a trailing dot removed (the original `fmt`).
fn fmt(value: f64) -> String {
    let rounded = (value * 1000.0).round() / 1000.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        return format!("{}", rounded.round() as i64);
    }
    format!("{rounded:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

fn fmt_fps(fps: f64) -> String {
    if (fps - fps.round()).abs() < 0.01 {
        format!("{}", fps.round() as i64)
    } else {
        format!("{fps:.2}")
    }
}

/// The `file://` URL string of a path, matching Swift's
/// `URL(fileURLWithPath:).absoluteString` on macOS:
///
/// - the path is Unicode **NFD**-normalised first (`é` → `e%CC%81`, `が` →
///   `%E3%81%8B%E3%82%99`, `Å` → `A%CC%8A`), as Foundation does for file URLs;
/// - on Unix a backslash is a legal filename character and is percent-encoded
///   (`%5C`), not treated as a separator; on Windows (untested) it is the
///   path separator and maps to `/`;
/// - `[` `]` `#` `%` `?` space and other non-path characters are
///   percent-encoded; `&'()` and the RFC 3986 path characters stay literal
///   (Swift leaves them so and `xml_escape` then escapes `&` in the XML).
///
/// Golden vectors below were measured with Foundation on this machine.
fn file_url_string(path: &str) -> String {
    let absolute = std::path::absolute(Path::new(path)).unwrap_or_else(|_| PathBuf::from(path));
    let raw = if cfg!(windows) {
        absolute.to_string_lossy().replace('\\', "/")
    } else {
        absolute.to_string_lossy().into_owned()
    };
    let mut text: String = raw.nfd().collect();
    if !text.starts_with('/') {
        text.insert(0, '/');
    }
    let mut out = String::from("file://");
    for byte in text.bytes() {
        let allowed = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'/'
                    | b':'
                    | b'@'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
            );
        if allowed {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Exact reduced rational time for FCPXML (`num/den` + `"s"`), the original
/// `FCPXMLExporter.Rational`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rational {
    num: i128,
    den: i128,
}

impl Rational {
    fn new(num: i128, den: i128) -> Rational {
        let den = den.max(1);
        let g = gcd(num.abs(), den);
        Rational {
            num: num / g,
            den: den / g,
        }
    }

    fn seconds(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    fn fcpxml(self) -> String {
        if self.num == 0 {
            "0s".to_string()
        } else if self.den == 1 {
            format!("{}s", self.num)
        } else {
            format!("{}/{}s", self.num, self.den)
        }
    }

    fn frame_duration(fps: f64) -> Rational {
        let candidates: [(f64, i128, i128); 9] = [
            (23.976, 1001, 24000),
            (24.0, 100, 2400),
            (25.0, 100, 2500),
            (29.97, 1001, 30000),
            (30.0, 100, 3000),
            (50.0, 100, 5000),
            (59.94, 1001, 60000),
            (60.0, 100, 6000),
            (120.0, 100, 12000),
        ];
        if let Some(best) = candidates
            .iter()
            .find(|candidate| (candidate.0 - fps).abs() < 0.05)
        {
            return Rational::new(best.1, best.2);
        }
        let rounded = if fps.is_finite() {
            fps.round().clamp(1.0, 1_000_000.0) as i128
        } else {
            1
        };
        Rational::new(100, rounded * 100)
    }

    /// Exact rational seconds for a floating-point time (the original
    /// `Rational.seconds(_:)`: milliseconds-scaled 60 kHz ticks).
    fn from_seconds(seconds: f64) -> Rational {
        let n = if seconds.is_finite() {
            (seconds * 60_000.0).round() as i128
        } else {
            0
        };
        Rational::new(n, 60_000)
    }

    fn add(self, other: Rational) -> Rational {
        Rational::new(
            self.num * other.den + other.num * self.den,
            self.den * other.den,
        )
    }

    fn sub(self, other: Rational) -> Rational {
        Rational::new(
            self.num * other.den - other.num * self.den,
            self.den * other.den,
        )
    }

    fn max(self, other: Rational) -> Rational {
        if self < other { other } else { self }
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.num * other.den).cmp(&(other.num * self.den))
    }
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::ClipTransform;
    use crate::model::Marker;
    use crate::text::{Rgba, TextStyle};
    use crate::transition::{Transition, TransitionKind};

    fn uid(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn video_asset(id: u128, name: &str, path: &str, has_audio: bool) -> MediaAsset {
        MediaAsset {
            id: uid(id),
            path: path.to_string(),
            relative_path: None,
            playable_path: None,
            name: name.to_string(),
            kind: MediaKind::Video,
            duration: 10.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio,
            bookmark: None,
            other: Default::default(),
        }
    }

    fn audio_asset(id: u128, name: &str, path: &str) -> MediaAsset {
        MediaAsset {
            id: uid(id),
            path: path.to_string(),
            relative_path: None,
            playable_path: None,
            name: name.to_string(),
            kind: MediaKind::Audio,
            duration: 10.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        }
    }

    fn clip(id: u128, track: Uuid, kind: ClipKind) -> Clip {
        Clip {
            id: uid(id),
            track_id: track,
            kind,
            duration: 1.0,
            ..Clip::default()
        }
    }

    /// The `resources` prefix shared by every document (empty project).
    fn contains_line(xml: &str, line: &str) -> bool {
        xml.lines().any(|candidate| candidate == line)
    }

    #[test]
    fn empty_timeline_is_one_frame_of_gap_with_escaped_names() {
        let project = Project::new(1920, 1080, 30.0);
        let xml = generate(&project, "My & Cut <1>");
        assert_eq!(
            xml,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE fcpxml>\n\
             <fcpxml version=\"1.10\">\n\
             \x20   <resources>\n\
             \x20       <format id=\"r1\" name=\"FFVideoFormat1080p30\" frameDuration=\"1001/30000s\" width=\"1920\" height=\"1080\" colorSpace=\"1-1-1 (Rec. 709)\"/>\n\
             \x20   </resources>\n\
             \x20   <library>\n\
             \x20       <event name=\"My &amp; Cut &lt;1&gt;\">\n\
             \x20           <project name=\"My &amp; Cut &lt;1&gt;\">\n\
             \x20               <sequence format=\"r1\" duration=\"1001/30000s\" tcStart=\"0s\" tcFormat=\"NDF\" audioLayout=\"stereo\" audioRate=\"48k\">\n\
             \x20                   <spine>\n\
             \x20                       <gap name=\"Gap\" offset=\"0s\" duration=\"1001/30000s\" start=\"0s\"/>\n\
             \x20                   </spine>\n\
             \x20               </sequence>\n\
             \x20           </project>\n\
             \x20       </event>\n\
             \x20   </library>\n\
             </fcpxml>\n"
        );
        // An empty title becomes "Untitled".
        let untitled = generate(&project, "");
        assert!(untitled.contains("<event name=\"Untitled\">"));
        assert!(untitled.contains("<project name=\"Untitled\">"));
    }

    #[test]
    fn linked_video_and_audio_export_as_one_asset_clip_with_gain() {
        let mut project = Project::new(1920, 1080, 30.0);
        let v_track = project.video_tracks[0].id;
        let a_track = project.audio_tracks[0].id;
        project.audio_tracks[0].gain_db = 1.0;
        project.assets.push(video_asset(
            10,
            "clip",
            "/nonexistent/editroom-fcpxml/My Clip.mov",
            true,
        ));
        let link = uid(99);
        let mut v = clip(1, v_track, ClipKind::Video);
        v.asset_id = Some(uid(10));
        v.link_id = Some(link);
        v.duration = 2.0;
        v.source_start = 0.5;
        let mut a = clip(2, a_track, ClipKind::Audio);
        a.asset_id = Some(uid(10));
        a.link_id = Some(link);
        a.duration = 2.0;
        a.source_start = 0.5;
        a.gain_db = -3.0;
        project.clips.push(v);
        project.clips.push(a);

        let xml = generate(&project, "Linked");
        // Same size/fps as the sequence: the asset's format is r1, its
        // resource r2. The linked audio adds the track's gain: -3 + 1 = -2 dB.
        assert!(contains_line(
            &xml,
            "        <asset id=\"r2\" name=\"clip\" start=\"0s\" duration=\"1001/100s\" hasVideo=\"1\" format=\"r1\" hasAudio=\"1\" audioSources=\"1\" audioChannels=\"2\" audioRate=\"48000\">"
        ));
        assert!(contains_line(
            &xml,
            "            <media-rep kind=\"original-media\" src=\"file:///nonexistent/editroom-fcpxml/My%20Clip.mov\"/>"
        ));
        assert!(contains_line(
            &xml,
            "                        <asset-clip ref=\"r2\" offset=\"0s\" name=\"clip\" duration=\"1001/500s\" start=\"1001/2000s\" format=\"r1\">"
        ));
        assert!(contains_line(
            &xml,
            "                            <adjust-volume amount=\"-2dB\"/>"
        ));
        assert_eq!(
            xml.matches("<asset-clip ").count(),
            1,
            "one synced asset-clip, no second audio clip:\n{xml}"
        );
        assert!(!xml.contains("<audio "), "{xml}");
        // The sequence lasts the clip's two seconds, not a trailing gap.
        assert!(xml.contains("duration=\"1001/500s\" tcStart=\"0s\""));
        assert_eq!(xml.matches("<gap ").count(), 0, "{xml}");
    }

    #[test]
    fn unlinked_video_uses_video_tag_and_extracted_audio_uses_audio_tag() {
        let mut project = Project::new(1920, 1080, 30.0);
        let v_track = project.video_tracks[0].id;
        let a1 = project.audio_tracks[0].id;
        let a2 = project.audio_tracks[1].id;
        project
            .assets
            .push(video_asset(10, "video.mov", "/nonexistent/v.mov", true));
        project
            .assets
            .push(audio_asset(11, "tone.wav", "/nonexistent/tone.wav"));
        let mut v = clip(1, v_track, ClipKind::Video);
        v.asset_id = Some(uid(10));
        v.duration = 1.0;
        let mut a1_clip = clip(2, a1, ClipKind::Audio);
        a1_clip.asset_id = Some(uid(11));
        a1_clip.start = 0.5;
        a1_clip.duration = 0.5;
        let mut a2_clip = clip(3, a2, ClipKind::Audio);
        a2_clip.asset_id = Some(uid(10));
        a2_clip.start = 0.5;
        a2_clip.duration = 0.5;
        project.clips.extend([v, a1_clip, a2_clip]);

        let xml = generate(&project, "Audio");
        // An unlinked video that carries audio is exported as <video> so FCP
        // does not play the file's audio twice.
        assert!(contains_line(
            &xml,
            "                        <video ref=\"r2\" offset=\"0s\" name=\"video.mov\" duration=\"1001/1000s\" start=\"0s\" format=\"r1\">"
        ));
        // A standalone audio file is an asset-clip on lane -1; audio taken
        // from a video file is an <audio> element on lane -2.
        assert!(contains_line(
            &xml,
            "                            <asset-clip ref=\"r3\" lane=\"-1\" offset=\"1001/2000s\" name=\"tone.wav\" duration=\"1001/2000s\" start=\"0s\" role=\"dialogue\"/>"
        ));
        assert!(contains_line(
            &xml,
            "                            <audio ref=\"r2\" lane=\"-2\" offset=\"1001/2000s\" name=\"video.mov\" duration=\"1001/2000s\" start=\"0s\" role=\"dialogue\"/>"
        ));
        // The audio assets declare their audio; the video asset has both.
        assert!(xml.contains("<asset id=\"r3\" name=\"tone.wav\" start=\"0s\" duration=\"1001/100s\" hasAudio=\"1\" audioSources=\"1\" audioChannels=\"2\" audioRate=\"48000\">"));
    }

    #[test]
    fn transitions_titles_solids_and_markers_match_the_original() {
        let mut project = Project::new(1920, 1080, 30.0);
        project
            .assets
            .push(video_asset(10, "clip.mov", "/nonexistent/clip.mov", false));
        let v1 = project.video_tracks[0].id;
        let v2 = project.video_tracks[1].id;
        let mut one = clip(1, v1, ClipKind::Video);
        one.asset_id = Some(uid(10));
        one.start = 0.0;
        one.duration = 1.0;
        let mut two = clip(2, v1, ClipKind::Video);
        two.asset_id = Some(uid(10));
        two.start = 1.0;
        two.duration = 1.0;
        two.transition_in = Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: 0.4,
            other: Default::default(),
        });
        let mut title = clip(3, v2, ClipKind::Text);
        title.id = Uuid::parse_str("AB12CD34-1111-4111-8111-111111111111").unwrap();
        title.start = 0.5;
        title.duration = 1.0;
        title.text = TextStyle {
            string: "A & B <c> \"d\" 'e'".into(),
            font_name: String::new(),
            bold: true,
            size: 110.0,
            color: Rgba::WHITE,
            ..Default::default()
        };
        let mut solid = clip(4, v2, ClipKind::Solid);
        solid.start = 1.5;
        solid.duration = 0.5;
        solid.color = Rgba::BLACK;
        project.clips.extend([one, two, title, solid]);
        project.markers = Some(vec![Marker::new(0.75, "Intro"), Marker::new(1.5, "")]);

        let xml = generate(&project, "Markers");
        // Resource IDs: r1 format, r2 asset, r3 dissolve, r4 title, r5 solid.
        assert!(contains_line(
            &xml,
            "        <effect id=\"r3\" name=\"Cross Dissolve\" uid=\"FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265\"/>"
        ));
        assert!(contains_line(
            &xml,
            "        <effect id=\"r4\" name=\"Basic Title\" uid=\".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti\"/>"
        ));
        assert!(contains_line(
            &xml,
            "        <effect id=\"r5\" name=\"Custom\" uid=\".../Generators.localized/Solids.localized/Custom.localized/Custom.motn\"/>"
        ));
        // The transition sits half its length before the cut: 1 - 0.4/2 = 0.8.
        assert!(contains_line(
            &xml,
            "                        <transition name=\"Cross Dissolve\" offset=\"801/1000s\" duration=\"1001/2500s\">"
        ));
        assert!(contains_line(
            &xml,
            "                            <filter-video ref=\"r3\" name=\"Cross Dissolve\"/>"
        ));
        // The title is a connected clip on lane +1, escaped, with its style.
        assert!(contains_line(
            &xml,
            "                            <title ref=\"r4\" lane=\"1\" offset=\"1001/2000s\" name=\"A &amp; B &lt;c&gt; &quot;d&quot; &apos;e&apos;\" duration=\"1001/1000s\" start=\"0s\">"
        ));
        assert!(contains_line(
            &xml,
            "                                    <text-style ref=\"ts_AB12CD34\">A &amp; B &lt;c&gt; &quot;d&quot; &apos;e&apos;</text-style>"
        ));
        assert!(contains_line(
            &xml,
            "                                    <text-style font=\"Helvetica\" fontSize=\"110\" fontColor=\"1 1 1 1\" bold=\"1\" alignment=\"center\"/>"
        ));
        // The solid is a connected video clip with the color parameter.
        assert!(contains_line(
            &xml,
            "                            <video ref=\"r5\" lane=\"1\" offset=\"1001/2000s\" name=\"Solid\" duration=\"1001/2000s\" start=\"0s\">"
        ));
        assert!(contains_line(
            &xml,
            "                                <param name=\"Color\" key=\"9999/999166631/999166633/5/999166635\" value=\"0 0 0 1\"/>"
        ));
        // Markers attach to the segment they fall in; an empty name is "Marker".
        assert!(contains_line(
            &xml,
            "                            <marker start=\"11011/15000s\" duration=\"1001/30000s\" value=\"Intro\"/>"
        ));
        assert!(contains_line(
            &xml,
            "                            <marker start=\"1001/2000s\" duration=\"1001/30000s\" value=\"Marker\"/>"
        ));
    }

    #[test]
    fn transform_speed_and_freeze_emit_adjust_transform_and_time_map() {
        let mut project = Project::new(1920, 1080, 30.0);
        project
            .assets
            .push(video_asset(10, "clip.mov", "/nonexistent/clip.mov", false));
        project.video_tracks[0].hidden = true;
        let v1 = project.video_tracks[0].id;
        let mut clip_with_speed = clip(1, v1, ClipKind::Video);
        clip_with_speed.asset_id = Some(uid(10));
        clip_with_speed.duration = 2.0;
        clip_with_speed.source_start = 1.0;
        clip_with_speed.speed = 2.0;
        clip_with_speed.transform = Some(ClipTransform {
            scale: 1.5,
            x: 0.1,
            y: 0.2,
            ..ClipTransform::default()
        });
        let mut frozen = clip(2, v1, ClipKind::Video);
        frozen.asset_id = Some(uid(10));
        frozen.start = 2.0;
        frozen.duration = 1.0;
        frozen.source_start = 0.5;
        frozen.freeze = Some(true);
        project.clips.extend([clip_with_speed, frozen]);

        let xml = generate(&project, "Motion");
        // Position is percent of frame height, +Y up: 0.1 * 100 * 16/9 = 17.778; -0.2 * 100.
        assert!(contains_line(
            &xml,
            "                            <adjust-transform position=\"17.778 -20\" scale=\"1.5 1.5\"/>"
        ));
        // Speed 2: source 1s -> 5s over a 2s clip; the hidden track is disabled.
        assert!(contains_line(
            &xml,
            "                        <asset-clip ref=\"r2\" offset=\"0s\" name=\"clip.mov\" duration=\"1001/500s\" start=\"1001/1000s\" format=\"r1\" enabled=\"0\">"
        ));
        assert!(contains_line(
            &xml,
            "                                <timept time=\"0s\" value=\"1s\" interp=\"smooth2\"/>"
        ));
        assert!(contains_line(
            &xml,
            "                                <timept time=\"1001/500s\" value=\"5s\" interp=\"smooth2\"/>"
        ));
        // Freeze: starts at 0s, both time points hold the frozen source time.
        assert!(contains_line(
            &xml,
            "                        <asset-clip ref=\"r2\" offset=\"1001/500s\" name=\"clip.mov\" duration=\"1001/1000s\" start=\"0s\" format=\"r1\" enabled=\"0\">"
        ));
        assert!(contains_line(
            &xml,
            "                                <timept time=\"0s\" value=\"1/2s\" interp=\"smooth2\"/>"
        ));
        assert!(contains_line(
            &xml,
            "                                <timept time=\"1001/1000s\" value=\"1/2s\" interp=\"smooth2\"/>"
        ));
    }

    #[test]
    fn muted_and_soloed_audio_tracks_emit_volume_and_enabled_attributes() {
        let mut project = Project::new(1920, 1080, 30.0);
        project
            .assets
            .push(audio_asset(10, "tone.wav", "/nonexistent/tone.wav"));
        let a1 = project.audio_tracks[0].id;
        let a2 = project.audio_tracks[1].id;
        project.audio_tracks[0].muted = true;
        project.audio_tracks[1].solo = true;
        project.audio_tracks[1].gain_db = 2.0;
        let mut muted = clip(1, a1, ClipKind::Audio);
        muted.asset_id = Some(uid(10));
        muted.duration = 1.0;
        let mut solo = clip(2, a2, ClipKind::Audio);
        solo.asset_id = Some(uid(10));
        solo.duration = 1.0;
        solo.gain_db = 3.0;
        project.clips.extend([muted, solo]);

        let xml = generate(&project, "Mix");
        // A muted track emits enabled="0" and -96 dB; the sole soloed track
        // keeps its track + clip gain (3 + 2 = 5 dB).
        assert!(contains_line(
            &xml,
            "                            <asset-clip ref=\"r2\" lane=\"-1\" offset=\"0s\" name=\"tone.wav\" duration=\"1001/1000s\" start=\"0s\" role=\"dialogue\" enabled=\"0\">"
        ));
        assert!(contains_line(
            &xml,
            "                                <adjust-volume amount=\"-96dB\"/>"
        ));
        assert!(contains_line(
            &xml,
            "                            <asset-clip ref=\"r2\" lane=\"-2\" offset=\"0s\" name=\"tone.wav\" duration=\"1001/1000s\" start=\"0s\" role=\"dialogue\">"
        ));
        assert!(contains_line(
            &xml,
            "                                <adjust-volume amount=\"5dB\"/>"
        ));
    }

    #[test]
    fn gaps_cover_leading_trailing_and_missing_media() {
        let mut project = Project::new(1920, 1080, 30.0);
        let v1 = project.video_tracks[0].id;
        let v2 = project.video_tracks[1].id;
        // V1 clip 1..2 with an asset that is not in the project: its slot
        // becomes an unnamed gap, and a leading gap covers 0..1.
        let mut missing = clip(1, v1, ClipKind::Video);
        missing.asset_id = Some(uid(404));
        missing.start = 1.0;
        missing.duration = 1.0;
        // Trailing: a 0.5 s clip at 2.5 on V1? Keep total at 2 s and add a
        // different-fps image asset on V2 at 0.5 (inside the leading gap).
        project.assets.push(MediaAsset {
            id: uid(11),
            path: "/nonexistent/pic.png".into(),
            relative_path: None,
            playable_path: None,
            name: "pic.png".into(),
            kind: MediaKind::Image,
            duration: 4.0,
            width: 1000,
            height: 500,
            fps: 24.0,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        });
        let mut image = clip(2, v2, ClipKind::Image);
        image.asset_id = Some(uid(11));
        image.start = 0.5;
        image.duration = 0.5;
        project.clips.extend([missing, image]);

        let xml = generate(&project, "Gaps");
        // Asset format r2 (24 fps, 1000x500) precedes its resource r3.
        assert!(contains_line(
            &xml,
            "        <format id=\"r2\" frameDuration=\"1001/24000s\" width=\"1000\" height=\"500\"/>"
        ));
        // Images declare duration 0s and only video.
        assert!(contains_line(
            &xml,
            "        <asset id=\"r3\" name=\"pic.png\" start=\"0s\" duration=\"0s\" hasVideo=\"1\" format=\"r2\">"
        ));
        // Leading gap carries the image clip as a connected child.
        assert!(contains_line(
            &xml,
            "                        <gap name=\"Gap\" offset=\"0s\" duration=\"1001/1000s\" start=\"0s\">"
        ));
        assert!(contains_line(
            &xml,
            "                            <video ref=\"r3\" lane=\"1\" offset=\"1001/2000s\" name=\"pic.png\" duration=\"1001/2000s\" start=\"0s\"/>"
        ));
        // The missing-media clip becomes an unnamed gap of its own.
        assert!(contains_line(
            &xml,
            "                        <gap offset=\"1001/1000s\" duration=\"1001/1000s\"/>"
        ));
        assert_eq!(xml.matches("<gap ").count(), 2, "{xml}");
        // Total duration is 2 s (60 frames at 30 fps).
        assert!(xml.contains("duration=\"1001/500s\" tcStart=\"0s\""));
    }

    #[test]
    fn frame_rates_and_hdr_follow_the_original_table() {
        // The original's 0.05 s tolerance makes 24 -> 23.976's entry and
        // 30 -> 29.97's entry (both within tolerance, listed first).
        let cases = [
            (23.976, "1001/24000s", "23.98"),
            (24.0, "1001/24000s", "24"),
            (25.0, "1/25s", "25"),
            (29.97, "1001/30000s", "29.97"),
            (30.0, "1001/30000s", "30"),
            (50.0, "1/50s", "50"),
            (59.94, "1001/60000s", "59.94"),
            (60.0, "1/60s", "60"),
            (120.0, "1/120s", "120"),
        ];
        for (fps, frame_duration, fps_label) in cases {
            let project = Project::new(1920, 1080, fps);
            let xml = generate(&project, "FPS");
            let expected = format!(
                "        <format id=\"r1\" name=\"FFVideoFormat1080p{fps_label}\" frameDuration=\"{frame_duration}\" width=\"1920\" height=\"1080\" colorSpace=\"1-1-1 (Rec. 709)\"/>"
            );
            assert!(contains_line(&xml, &expected), "{fps}: {xml}");
        }
        // A rate outside the table falls back to 1/round(fps).
        let odd = generate(&Project::new(1920, 1080, 12.5), "Odd");
        assert!(contains_line(
            &odd,
            "        <format id=\"r1\" name=\"FFVideoFormat1080p12.50\" frameDuration=\"1/13s\" width=\"1920\" height=\"1080\" colorSpace=\"1-1-1 (Rec. 709)\"/>"
        ));
        // HDR sequences are Rec. 2020 HLG.
        let mut hdr = Project::new(3840, 2160, 30.0);
        hdr.hdr = Some(true);
        let xml = generate(&hdr, "HDR");
        assert!(xml.contains("name=\"FFVideoFormat2160p30\""));
        assert!(xml.contains("colorSpace=\"9-18-9 (Rec. 2020 HLG)\""));
    }

    #[test]
    fn formatting_helpers_match_the_swift_originals() {
        assert_eq!(fmt(0.0), "0");
        assert_eq!(fmt(-0.0), "0");
        assert_eq!(fmt(1.0), "1");
        assert_eq!(fmt(1.5), "1.5");
        assert_eq!(fmt(17.777777), "17.778");
        assert_eq!(fmt(-1.2345), "-1.235");
        assert_eq!(fmt(0.0004), "0");
        assert_eq!(fmt(100.0), "100");
        assert_eq!(fmt_fps(30.0), "30");
        assert_eq!(fmt_fps(23.976), "23.98");
        assert_eq!(fmt_fps(12.5), "12.50");
        // Rational times: reduced, "0s" for zero, integer without /1.
        assert_eq!(Rational::new(0, 30).fcpxml(), "0s");
        assert_eq!(Rational::new(60, 30).fcpxml(), "2s");
        assert_eq!(Rational::new(15, 30).fcpxml(), "1/2s");
        assert_eq!(Rational::from_seconds(0.5).fcpxml(), "1/2s");
        assert_eq!(Rational::from_seconds(1.0).fcpxml(), "1s");
        assert_eq!(Rational::from_seconds(-0.5).fcpxml(), "-1/2s");
        assert_eq!(Rational::frame_duration(30.0).fcpxml(), "1001/30000s");
        assert_eq!(Rational::frame_duration(25.0).fcpxml(), "1/25s");
        assert_eq!(Rational::frame_duration(29.97).fcpxml(), "1001/30000s");
        assert_eq!(
            snap(0.5, Rational::frame_duration(30.0)).fcpxml(),
            "1001/2000s"
        );
        assert_eq!(snap(-1.0, Rational::frame_duration(30.0)).fcpxml(), "0s");
        // XML escaping handles all five characters.
        assert_eq!(
            xml_escape("a&b<c>d\"e'f"),
            "a&amp;b&lt;c&gt;d&quot;e&apos;f"
        );
        assert_eq!(xml_escape("&amp;"), "&amp;amp;");
        // Golden vectors measured with Swift Foundation on macOS:
        // URL(fileURLWithPath:).absoluteString.
        // Spaces, #, %, ? and brackets are percent-encoded; &'() stay literal.
        assert_eq!(
            file_url_string("/a/My Clip #1.mov"),
            "file:///a/My%20Clip%20%231.mov"
        );
        assert_eq!(file_url_string("/a/b%c?d.mov"), "file:///a/b%25c%3Fd.mov");
        assert_eq!(file_url_string("/a/[x].mov"), "file:///a/%5Bx%5D.mov");
        assert_eq!(file_url_string("/a/&'().mov"), "file:///a/&'().mov");
        // On Unix a backslash is a filename character, encoded as %5C.
        assert_eq!(file_url_string("/a/a\\b.mov"), "file:///a/a%5Cb.mov");
        // Foundation writes file URLs in NFD: e + U+0301, A + U+030A,
        // and が decomposes to か + U+3099.
        assert_eq!(file_url_string("/a/é.mov"), "file:///a/e%CC%81.mov");
        assert_eq!(file_url_string("/a/Å.mov"), "file:///a/A%CC%8A.mov");
        assert_eq!(
            file_url_string("/a/が.mov"),
            "file:///a/%E3%81%8B%E3%82%99.mov"
        );
        assert_eq!(file_url_string("/a/plain.mov"), "file:///a/plain.mov");
    }

    #[test]
    fn export_fcpxml_writes_the_document_and_replaces_atomically() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-project-tests"));
        let dir = base.join("editroom-project-tests").join(format!(
            "fcpxml-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let out = dir.join("Cut.fcpxml");
        let project = Project::new(1920, 1080, 30.0);
        export_fcpxml(&project, "Cut", &out).expect("write fcpxml");
        let text = std::fs::read_to_string(&out).expect("read");
        assert_eq!(text, generate(&project, "Cut"));
        // A second write replaces the file and leaves no temporary behind.
        let mut changed = project.clone();
        changed
            .clips
            .push(clip(1, changed.video_tracks[0].id, ClipKind::Solid));
        export_fcpxml(&changed, "Cut", &out).expect("rewrite fcpxml");
        let text = std::fs::read_to_string(&out).expect("read again");
        assert!(text.contains("name=\"Solid\""));
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "Cut.fcpxml")
            .collect();
        assert!(leftovers.is_empty(), "leftover files: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

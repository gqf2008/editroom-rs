//! Deciding how a project exports (`plan`) and building the ffmpeg argument
//! list for it.
//!
//! Two strategies:
//!
//! - **StreamCopy** only when the export would be byte-for-byte the source's
//!   own bytes: exactly one video clip covering the whole range unmodified,
//!   at most its linked audio clip riding along unmodified, and source
//!   codecs mp4 can hold. Anything else would change bytes, so it re-encodes.
//! - **Reencode**: one ffmpeg call per export. Video clips become sequential
//!   `-i` inputs (gaps become `color=black` inputs) joined by `concat`;
//!   audible audio clips each become an input mixed by `amix` at 48 kHz
//!   stereo.
//!
//! Times are trimmed to the in/out range first; only what survives the range
//! is validated, so a broken clip outside the range does not block an export
//! that never shows it.

use std::path::Path;

use serde_json::Value;

use editroom_audio::fade::FadeCurve;
use editroom_project::{Clip, ClipKind, ExportCodec, ExportSettings, Project};

use crate::audio::{
    AUDIO_INPUT_PLACEHOLDER, AudioClipPlan, AudioRenderPlan, AudioTrackPlan, parse_equalizer,
    parse_fade_curve, parse_voice_isolation,
};
use crate::error::{ExportError, Result, unsupported_clip};
use crate::ffmpeg::{encoders, ffprobe};
use crate::options::{Container, ExportOptions};

/// How the export produces its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Strategy {
    /// Remux the source's own packets (`-c copy`): instant, no quality loss.
    StreamCopy,
    /// Decode and encode again. `video_encoder` is the ffmpeg encoder name
    /// the plan picked (`h264_videotoolbox` on macOS, `hevc_videotoolbox`
    /// for HEVC, `libopenh264` — the BSD-licensed software fallback — when
    /// the machine's ffmpeg has no VideoToolbox H.264 encoder; `libx264` /
    /// `libx265` are GPL and are never selected).
    ///
    /// An audio-only (WAV) export reports [`crate::AUDIO_MIX_ENCODER`]
    /// (`"audio_mix"`) here: there are no video frames, the file is the
    /// DSP audio mix and no encoder ran. Consumers that print the strategy
    /// map that value to `audio_mix` rather than `reencode:audio_mix`.
    Reencode { video_encoder: String },
}

/// A complete export recipe: strategy, range, and the exact ffmpeg argument
/// list (without the program name and without the output path — `export`
/// appends the output as the last argument).
#[derive(Clone, Debug, PartialEq)]
pub struct ExportPlan {
    pub strategy: Strategy,
    /// The exported timeline range in seconds (in/out points; unset ends
    /// default to 0 / project duration).
    pub range: (f64, f64),
    /// `range.1 - range.0`, the length ffmpeg will produce.
    pub total: f64,
    /// The full ffmpeg argument list, ready to run with the output path
    /// appended.
    pub command: Vec<String>,
    /// Human-readable explanations: why copy or re-encode, what was skipped
    /// (muted tracks, hidden tracks, unapplied ducking).
    pub notes: Vec<String>,
    /// Audio to render (mix, loudness, limiter) before ffmpeg runs; `None`
    /// when the plan has no DSP audio step (always `None` from `plan`).
    pub audio: Option<AudioRenderPlan>,
}

/// One clip's visible/audible slice of the export range.
struct ClipSeg<'a> {
    clip: &'a Clip,
    /// The clip's track gain (audio only; 0 for video segments).
    track_gain_db: f64,
    /// In-range timeline span.
    start: f64,
    end: f64,
    /// Source position shown at `start`.
    source_start: f64,
}

impl ClipSeg<'_> {
    fn asset<'p>(&self, project: &'p Project) -> Option<&'p editroom_project::MediaAsset> {
        self.clip.asset_id.and_then(|id| project.asset(id))
    }

    fn asset_path<'p>(&self, project: &'p Project) -> Option<&'p str> {
        self.asset(project).map(|asset| asset.url())
    }
}

/// Time comparisons at this granularity are "equal".
const EPS: f64 = 1e-6;

/// The argument prefix every export command starts with (the original's
/// `FFmpeg.run` plus progress reporting): `MediaStore.swift:875–878`.
/// There is no `-y`: `run::export` writes to a fresh temporary file beside
/// the destination and renames it into place on success, so ffmpeg never
/// has to overwrite an existing file.
const GLOBAL_ARGS: [&str; 7] = [
    "-hide_banner",
    "-loglevel",
    "error",
    "-nostdin",
    "-progress",
    "pipe:1",
    "-nostats",
];

/// Seconds formatted for an ffmpeg argument: six decimals, trailing zeros
/// trimmed (`4.000000` → `4`, `29.97` stays `29.97`).
fn num(value: f64) -> String {
    let text = format!("{value:.6}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// A whole frame at the project's frame rate — the tolerance for "covers the
/// whole range" and "duration matches the asset".
fn frame(fps: f64) -> f64 {
    1.0 / fps
}

/// Effect flags and settings this exporter cannot honour, read from `other`
/// verbatim (the project crate keeps them unmodelled).
fn flag_present(clip: &Clip, key: &str) -> bool {
    matches!(clip.other.get(key), Some(value) if value != &serde_json::Value::Null)
}

fn unsupported_effects(clip: &Clip) -> Option<&'static str> {
    if flag_present(clip, "ramp") {
        return Some("has a speed ramp");
    }
    if flag_present(clip, "freeze") {
        return Some("is a freeze frame");
    }
    if flag_present(clip, "reversed")
        || flag_present(clip, "reversedFrom")
        || flag_present(clip, "playsBackwards")
    {
        return Some("plays backwards");
    }
    if flag_present(clip, "transitionIn") || flag_present(clip, "transitionOut") {
        return Some("has a transition");
    }
    None
}

/// The checks every media-playing clip must pass before it can be exported:
/// its asset must exist on disk, its speed must be 1, and it must carry no
/// effect this phase cannot render.
fn check_media_clip(project: &Project, clip: &Clip) -> Result<()> {
    let Some(asset_id) = clip.asset_id else {
        return Err(unsupported_clip(clip.id, "plays media but has no assetID"));
    };
    let Some(asset) = project.asset(asset_id) else {
        return Err(unsupported_clip(
            clip.id,
            "references a missing asset (not in the project library)",
        ));
    };
    if !Path::new(asset.url()).exists() {
        return Err(unsupported_clip(
            clip.id,
            &format!("asset file does not exist: {}", asset.url()),
        ));
    }
    if (clip.speed - 1.0).abs() > EPS {
        return Err(unsupported_clip(
            clip.id,
            &format!(
                "speed is {} (only speed 1 exports this phase)",
                num(clip.speed)
            ),
        ));
    }
    if let Some(why) = unsupported_effects(clip) {
        return Err(unsupported_clip(clip.id, why));
    }
    Ok(())
}

/// Decides how `project` exports and builds the ffmpeg command for it.
///
/// Runs `ffprobe` on the source file only when the stream-copy path is a
/// candidate, and `-encoders` once when re-encoding. Anything the timeline
/// holds that this phase cannot export is an [`ExportError::Unsupported`]
/// naming the clip — never a silent downgrade.
pub fn plan(project: &Project, ffmpeg: &Path) -> Result<ExportPlan> {
    if !crate::ffmpeg::is_executable(ffmpeg) {
        return Err(ExportError::FfmpegNotFound);
    }
    if project.hdr == Some(true) {
        return Err(ExportError::Unsupported(
            "the project is HDR (hdr = true); this phase exports SDR Rec.709 only".into(),
        ));
    }
    if project.fps <= 0.0 {
        return Err(ExportError::Unsupported(format!(
            "project fps is {} (must be positive)",
            num(project.fps)
        )));
    }
    if project.width == 0 || project.height == 0 {
        return Err(ExportError::Unsupported(format!(
            "project frame size is {}x{} (must be positive)",
            project.width, project.height
        )));
    }

    let range = (
        project.in_point.unwrap_or(0.0).max(0.0),
        project.out_point.unwrap_or_else(|| project.duration()),
    );
    let total = range.1 - range.0;
    if total <= EPS {
        return Err(ExportError::Unsupported(
            "nothing to export: the in/out range is empty (and there are no clips)".into(),
        ));
    }

    let mut notes = Vec::new();
    let video = video_segments(project, range, &mut notes)?;
    let audio = audio_segments(project, range, &mut notes)?;

    if video.is_empty() && audio.is_empty() {
        return Err(ExportError::Unsupported(
            "nothing to export: the timeline has no clips in the selected range".into(),
        ));
    }

    if let Some(plan) = stream_copy(project, ffmpeg, range, total, &video, &audio, notes.clone())? {
        return Ok(plan);
    }
    reencode(project, ffmpeg, range, total, &video, &audio, notes)
}

/// Video clips that survive the range, on non-hidden video tracks, earliest
/// first, each validated.
fn video_segments<'p>(
    project: &'p Project,
    range: (f64, f64),
    notes: &mut Vec<String>,
) -> Result<Vec<ClipSeg<'p>>> {
    let mut segments = Vec::new();
    for (index, track) in project.video_tracks.iter().enumerate() {
        let mut track_clips = Vec::new();
        for clip in project.clips_on(track.id) {
            let Some(seg) = in_range(clip, range) else {
                continue;
            };
            if track.hidden {
                // Not an error: hidden means "not in the picture"
                // (original `Track.hidden`), so nothing here to export.
                track_clips.push(clip.id.to_string());
                continue;
            }
            if clip.kind != ClipKind::Video {
                return Err(unsupported_clip(
                    clip.id,
                    &format!(
                        "is a {:?} clip; text, solid and image clips do not export this phase",
                        clip.kind
                    ),
                ));
            }
            check_media_clip(project, clip)?;
            track_clips.push(clip.id.to_string());
            segments.push(ClipSeg {
                clip,
                track_gain_db: 0.0,
                start: seg.0,
                end: seg.1,
                source_start: clip.source_start + (seg.0 - clip.start) * clip.speed,
            });
        }
        if !track_clips.is_empty() && track.hidden {
            notes.push(format!(
                "video track V{} is hidden: {} clip(s) on it are not in the picture and are skipped",
                index + 1,
                track_clips.len()
            ));
        }
    }
    segments.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for pair in segments.windows(2) {
        if pair[1].start < pair[0].end - EPS {
            return Err(ExportError::Unsupported(format!(
                "video clips {} and {} overlap in time ({}..{} vs {}..{}); layering does not export this phase",
                pair[0].clip.id,
                pair[1].clip.id,
                num(pair[0].start),
                num(pair[0].end),
                num(pair[1].start),
                num(pair[1].end),
            )));
        }
    }
    Ok(segments)
}

/// Audio clips that survive the range, on audible audio tracks, earliest
/// first, each validated.
fn audio_segments<'p>(
    project: &'p Project,
    range: (f64, f64),
    notes: &mut Vec<String>,
) -> Result<Vec<ClipSeg<'p>>> {
    let mut duck_noted = false;
    let mut segments = Vec::new();
    for (index, track) in project.audio_tracks.iter().enumerate() {
        let in_range_ids: Vec<&Clip> = project
            .clips_on(track.id)
            .into_iter()
            .filter(|clip| in_range(clip, range).is_some())
            .collect();
        if in_range_ids.is_empty() {
            continue;
        }
        if !project.is_audible(track) {
            if track.muted {
                notes.push(format!(
                    "audio track A{} is muted: {} clip(s) skipped",
                    index + 1,
                    in_range_ids.len()
                ));
            } else {
                notes.push(format!(
                    "audio track A{} is silenced by another track's solo: {} clip(s) skipped",
                    index + 1,
                    in_range_ids.len()
                ));
            }
            continue;
        }
        if track.duck_under.is_some() && !duck_noted {
            duck_noted = true;
            notes.push(
                "ducking (duckUnder/duckDB) is not applied this phase; tracks export at their own gain".into(),
            );
        }
        for clip in in_range_ids {
            if clip.kind != ClipKind::Audio {
                return Err(unsupported_clip(
                    clip.id,
                    &format!(
                        "is a {:?} clip sitting on an audio track; the project model does not put those there",
                        clip.kind
                    ),
                ));
            }
            check_media_clip(project, clip)?;
            let Some(seg) = in_range(clip, range) else {
                continue;
            };
            segments.push(ClipSeg {
                clip,
                track_gain_db: track.gain_db,
                start: seg.0,
                end: seg.1,
                source_start: clip.source_start + (seg.0 - clip.start) * clip.speed,
            });
        }
    }
    segments.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(segments)
}

/// A clip's intersection with the export range, None when it does not reach
/// into the range at all.
pub(crate) fn in_range(clip: &Clip, range: (f64, f64)) -> Option<(f64, f64)> {
    let start = clip.start.max(range.0);
    let end = clip.end().min(range.1);
    (end > start + EPS).then_some((start, end))
}

/// The stream-copy plan when the timeline is plain enough to copy the
/// source's bytes untouched; None when anything requires re-encoding.
///
/// Eligibility (all must hold):
/// - exactly one video clip in range, covering the range exactly, full
///   source from 0 at speed 1, no picture fades, no effects;
/// - sound: none, or exactly its linked audio clip on the same file with the
///   same span, 0 dB everywhere and no fades; no other audible audio;
/// - at most one video and one audio stream, H.264/HEVC video, and audio in
///   AAC/MP3/ALAC (or none) — verified with ffprobe, not trusted from
///   project metadata.
#[allow(clippy::too_many_arguments)]
fn stream_copy<'p>(
    project: &'p Project,
    ffmpeg: &Path,
    range: (f64, f64),
    total: f64,
    video: &[ClipSeg<'p>],
    audio: &[ClipSeg<'p>],
    mut notes: Vec<String>,
) -> Result<Option<ExportPlan>> {
    let tol = frame(project.fps);
    let [v] = video else {
        return Ok(None);
    };
    let clip = v.clip;
    // The range must cover the whole clip (head and tail), not just agree
    // with the clipped segment: an out point inside the clip drops frames.
    if (clip.start - range.0).abs() > tol || (clip.end() - range.1).abs() > tol {
        return Ok(None);
    }
    if v.source_start.abs() > tol {
        return Ok(None); // starts mid-source
    }
    let Some(asset) = v.asset(project) else {
        return Ok(None);
    };
    let probed = ffprobe(Path::new(asset.url()), ffmpeg)?;
    let video_stream = probed.streams.iter().find(|stream| stream.kind == "video");
    let audio_streams: Vec<_> = probed
        .streams
        .iter()
        .filter(|stream| stream.kind == "audio")
        .collect();
    let Some(video_stream) = video_stream else {
        return Ok(None);
    };
    if probed.streams.iter().filter(|s| s.kind == "video").count() > 1 {
        return Ok(None);
    }
    if !matches!(video_stream.codec.as_str(), "h264" | "hevc") {
        return Ok(None);
    }
    if audio_streams.len() > 1 {
        return Ok(None);
    }
    let source_codec_ok = audio_streams
        .first()
        .is_none_or(|stream| matches!(stream.codec.as_str(), "aac" | "mp3" | "alac"));
    if !source_codec_ok {
        return Ok(None);
    }
    // Duration ≈ asset duration, within one frame. Trust the probe, falling
    // back to the project's import metadata.
    let source_duration = if probed.duration > 0.0 {
        probed.duration
    } else {
        asset.duration
    };
    if (clip.duration - source_duration).abs() > tol {
        return Ok(None);
    }
    if clip.fade_in.abs() > EPS || clip.fade_out.abs() > EPS {
        return Ok(None); // picture fades would change bytes
    }

    // Sound: none, or exactly the linked twin, unmodified.
    let mut linked_audio: Option<&ClipSeg> = None;
    for seg in audio {
        let same_link = seg.clip.link_id.is_some()
            && seg.clip.link_id == clip.link_id
            && seg.asset_path(project) == Some(asset.url());
        if same_link {
            if linked_audio.is_some() {
                return Ok(None); // two copies of the same sound: ambiguous
            }
            linked_audio = Some(seg);
        } else {
            return Ok(None); // an independent audible clip needs a mix
        }
    }
    if !audio_streams.is_empty() && linked_audio.is_none() {
        // The source carries sound but the timeline silences it (muted or
        // soloed away): copying would export sound the timeline does not play.
        return Ok(None);
    }
    if let Some(a) = linked_audio
        && ((a.start - v.start).abs() > tol
            || (a.end - v.end).abs() > tol
            || a.clip.gain_db.abs() > EPS
            || a.track_gain_db.abs() > EPS
            || a.clip.fade_in.abs() > EPS
            || a.clip.fade_out.abs() > EPS)
    {
        return Ok(None);
    }

    let hevc = video_stream.codec == "hevc";
    let mut command: Vec<String> = GLOBAL_ARGS.iter().map(|arg| arg.to_string()).collect();
    command.push("-i".into());
    command.push(asset.url().to_string());
    command.push("-map".into());
    command.push("0:v:0".into());
    command.push("-map".into());
    command.push("0:a:0?".into());
    command.push("-c".into());
    command.push("copy".into());
    if hevc {
        // HEVC into mp4 needs the Apple-compatible tag to play anywhere.
        command.push("-tag:v".into());
        command.push("hvc1".into());
    }
    command.push("-movflags".into());
    command.push("+faststart".into());

    notes.insert(
        0,
        format!(
            "stream copy: one untrimmed {} clip covers the whole range, so the source's own packets are reused",
            video_stream.codec
        ),
    );
    if audio_streams.is_empty() {
        notes.push("the source has no audio track; the export is video-only".into());
    }
    if hevc {
        notes.push("HEVC video tagged hvc1 so QuickTime plays it".into());
    }
    Ok(Some(ExportPlan {
        strategy: Strategy::StreamCopy,
        range,
        total,
        command,
        notes,
        audio: None,
    }))
}

/// The general path: one ffmpeg call that lays the video clips out in
/// sequence (gaps become black inputs), mixes the audible audio at 48 kHz
/// stereo, and encodes H.264 + AAC into mp4.
fn reencode<'p>(
    project: &'p Project,
    ffmpeg: &Path,
    range: (f64, f64),
    total: f64,
    video: &[ClipSeg<'p>],
    audio: &[ClipSeg<'p>],
    mut notes: Vec<String>,
) -> Result<ExportPlan> {
    let fps = project.fps;
    let (width, height) = (project.width, project.height);

    let available = encoders(ffmpeg)?;
    let (encoder, encoder_args): (&str, Vec<String>) =
        if available.contains_key("h264_videotoolbox") {
            (
                "h264_videotoolbox",
                vec![
                    "-c:v",
                    "h264_videotoolbox",
                    "-q:v",
                    "65",
                    "-pix_fmt",
                    "yuv420p",
                ]
                .into_iter()
                .map(String::from)
                .collect(),
            )
        } else if available.contains_key("libopenh264") {
            // Software fallback is BSD-licensed libopenh264, never GPL libx264
            // (AGENTS.md §11, docs/ARCHITECTURE.md §4.6, §8).
            let bitrate = software_h264_bitrate(width, height, fps);
            (
                "libopenh264",
                vec![
                    "-c:v".to_string(),
                    "libopenh264".to_string(),
                    "-b:v".to_string(),
                    bitrate,
                    "-pix_fmt".to_string(),
                    "yuv420p".to_string(),
                ],
            )
        } else {
            return Err(ExportError::Unsupported(format!(
                "this ffmpeg (at {}) can encode neither h264_videotoolbox nor libopenh264; \
                 no H.264 encoder is available for re-encoding",
                ffmpeg.display()
            )));
        };
    notes.push(format!(
        "re-encode: video {encoder}, audio aac 192k, {}x{} @ {} fps, container mp4 (+faststart)",
        width,
        height,
        num(fps)
    ));
    if video.is_empty() {
        notes.push("no video clips in range: the picture is black for the whole export".into());
    }

    // Video: clip and gap elements covering [range.0, range.1]. Boundaries
    // are rounded on the global timeline frame grid (`round(t*fps)`), so no
    // rounding error accumulates across many clips.
    let mut elements: Vec<Element<'_>> = Vec::new();
    let mut cursor = range.0;
    for seg in video {
        if seg.start > cursor + EPS {
            elements.push(Element::Gap(seg.start - cursor));
        }
        elements.push(Element::Clip(seg));
        cursor = cursor.max(seg.end);
    }
    if range.1 > cursor + EPS {
        elements.push(Element::Gap(range.1 - cursor));
    }
    let frame_at = |t: f64| -> i64 { ((t - range.0) * fps).round() as i64 };
    let gap_spans: Vec<(f64, f64)> = elements
        .iter()
        .fold(
            (range.0, Vec::new()),
            |(cursor, mut spans), element| match element {
                Element::Gap(seconds) => {
                    let start = cursor;
                    let end = cursor + seconds;
                    spans.push((start, end));
                    (end, spans)
                }
                Element::Clip(seg) => (cursor.max(seg.end), spans),
            },
        )
        .1;
    let mut gap_index = 0usize;

    let mut command: Vec<String> = GLOBAL_ARGS.iter().map(|arg| arg.to_string()).collect();
    let mut graph: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut input_index = 0usize;

    for element in &elements {
        match element {
            Element::Clip(seg) => {
                let file = seg.asset_path(project).unwrap_or_default().to_string();
                command.push("-ss".into());
                command.push(num(seg.source_start));
                command.push("-t".into());
                command.push(num(seg.end - seg.start));
                command.push("-i".into());
                command.push(file);
                let mut chain = format!(
                    "[{input_index}:v]fps={},scale={width}:{height}:force_original_aspect_ratio=decrease,\
pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=yuv420p",
                    num(fps)
                );
                // Picture fades follow Clip.fadeGain(at:) on the clip's own
                // timeline span (`TimelineCompositor.swift:107` uses
                // fadeStart = clip.start, fadeEnd = clip.end).
                let fade_in = seg.clip.fade_in.clamp(0.0, seg.clip.duration.max(0.0));
                let fade_out = seg.clip.fade_out.clamp(0.0, seg.clip.duration.max(0.0));
                if fade_in > EPS || fade_out > EPS {
                    // Clip fades are anchored on the clip's own timeline span
                    // (Clip.fadeGain(at:)), so shift PTS to timeline time for
                    // the fade filters and back afterwards.
                    chain.push_str(&format!(",setpts=PTS+{}/TB", num(seg.start)));
                    if fade_in > EPS {
                        chain.push_str(&format!(
                            ",fade=t=in:st={}:d={}",
                            num(seg.clip.start),
                            num(fade_in)
                        ));
                    }
                    if fade_out > EPS {
                        chain.push_str(&format!(
                            ",fade=t=out:st={}:d={}",
                            num(seg.clip.end() - fade_out),
                            num(fade_out)
                        ));
                    }
                }
                let seg_frames = (frame_at(seg.end) - frame_at(seg.start)).max(1) as u64;
                chain.push_str(&format!(
                    ",trim=end_frame={},setpts=PTS-STARTPTS[v{input_index}]",
                    seg_frames
                ));
                graph.push(chain);
                labels.push(format!("[v{input_index}]"));
                input_index += 1;
            }
            Element::Gap(_seconds) => {
                // The gap runs from the previous element's end to the next
                // one's start; take the difference of their global frame
                // indices rather than rounding this stretch on its own.
                let gap_start = gap_spans[gap_index].0;
                let gap_end = gap_spans[gap_index].1;
                gap_index += 1;
                let gap_frames = (frame_at(gap_end) - frame_at(gap_start)).max(1) as u64;
                command.push("-f".into());
                command.push("lavfi".into());
                command.push("-i".into());
                command.push(format!(
                    "color=c=black:s={width}x{height}:r={}:d={}",
                    num(fps),
                    num(gap_frames as f64 / fps)
                ));
                graph.push(format!(
                    "[{input_index}:v]format=yuv420p,setsar=1[v{input_index}]"
                ));
                labels.push(format!("[v{input_index}]"));
                input_index += 1;
            }
        }
    }
    graph.push(format!(
        "{}concat=n={}:v=1:a=0[vout]",
        labels.concat(),
        labels.len()
    ));

    // Audio: one input per audible clip, positioned with adelay, mixed.
    for seg in audio {
        let file = seg.asset_path(project).unwrap_or_default().to_string();
        command.push("-ss".into());
        command.push(num(seg.source_start));
        command.push("-t".into());
        command.push(num(seg.end - seg.start));
        command.push("-i".into());
        command.push(file);
    }
    if !audio.is_empty() {
        let mut amix_labels = Vec::new();
        for (index, seg) in audio.iter().enumerate() {
            let b = input_index + index;
            let delay_ms = ((seg.start - range.0) * 1000.0).round().max(0.0) as i64;
            let gain = seg.clip.gain_db + seg.track_gain_db;
            let mut chain = format!(
                "[{b}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,volume={}dB",
                num(gain)
            );
            let span = seg.end - seg.start;
            if seg.clip.fade_in > EPS {
                chain.push_str(&format!(
                    ",afade=t=in:st=0:d={}",
                    num(seg.clip.fade_in.min(span))
                ));
            }
            if seg.clip.fade_out > EPS {
                chain.push_str(&format!(
                    ",afade=t=out:st={}:d={}",
                    num(span - seg.clip.fade_out.min(span)),
                    num(seg.clip.fade_out.min(span))
                ));
            }
            chain.push_str(&format!(
                ",adelay={delay_ms}|{delay_ms},apad,atrim=0:{}[a{index}]",
                num(total)
            ));
            graph.push(chain);
            amix_labels.push(format!("[a{index}]"));
        }
        graph.push(format!(
            "{}amix=inputs={}:normalize=0:dropout_transition=0,atrim=0:{}[aout]",
            amix_labels.concat(),
            audio.len(),
            num(total)
        ));
        notes.push(format!(
            "audio: {} clip(s) mixed at 48 kHz stereo, aac 192k",
            audio.len()
        ));
    } else {
        notes.push("no audio clips in range: the export is silent".into());
    }

    command.push("-filter_complex".into());
    command.push(graph.join(";"));
    command.push("-map".into());
    command.push("[vout]".into());
    if !audio.is_empty() {
        command.push("-map".into());
        command.push("[aout]".into());
    }
    for arg in encoder_args {
        command.push(arg);
    }
    if !audio.is_empty() {
        command.push("-c:a".into());
        command.push("aac".into());
        command.push("-b:a".into());
        command.push("192k".into());
    }
    command.push("-movflags".into());
    command.push("+faststart".into());

    Ok(ExportPlan {
        strategy: Strategy::Reencode {
            video_encoder: encoder.to_string(),
        },
        range,
        total,
        command,
        notes,
        audio: None,
    })
}

/// The bitrate argument for the 1-bitrate `libopenh264` software fallback of
/// the P1 `plan()` path: the original's high-quality 0.2 bits per pixel at
/// up to 60 fps, at least 200 kbit/s. `plan()` has no `ExportOptions`, so it
/// always uses the high tier; `plan_with` uses [`encoder_rate`] and honours
/// the codec and quality settings.
fn software_h264_bitrate(width: u32, height: u32, fps: f64) -> String {
    let bits = f64::from(width) * f64::from(height) * fps.min(60.0) * 0.2;
    format!("{}k", (bits / 1000.0).round().max(200.0) as i64)
}

/// One slot in the output video sequence: a clip, or black between clips.
enum Element<'a> {
    Clip(&'a ClipSeg<'a>),
    Gap(f64),
}

/// Decides how `project` exports with `options`: the general re-encode
/// path plus a DSP audio render (multi-track mix with gains, fade curves,
/// per-clip EQ, mute/solo, ducking, speed resampling and voice-isolation
/// substitute; EBU R128 loudness target; true-peak limiter) and reframing
/// (vertical/square/portrait/any aspect crop and output size).
///
/// `plan(project, ffmpeg)` is unchanged: its P1 filter-graph audio path and
/// stream copy stay as they were. This function always re-encodes and hands
/// ffmpeg a rendered 48 kHz stereo WAV as the audio input.
pub fn plan_with(project: &Project, ffmpeg: &Path, options: &ExportOptions) -> Result<ExportPlan> {
    if !crate::ffmpeg::is_executable(ffmpeg) {
        return Err(ExportError::FfmpegNotFound);
    }
    if project.hdr == Some(true) {
        return Err(ExportError::Unsupported(
            "the project is HDR (hdr = true); this phase exports SDR Rec.709 only".into(),
        ));
    }
    if project.fps <= 0.0 {
        return Err(ExportError::Unsupported(format!(
            "project fps is {} (must be positive)",
            num(project.fps)
        )));
    }
    if project.width == 0 || project.height == 0 {
        return Err(ExportError::Unsupported(format!(
            "project frame size is {}x{} (must be positive)",
            project.width, project.height
        )));
    }
    if let Some(target) = options.loudness_lufs
        && (!target.is_finite() || !(-70.0..=0.0).contains(&target))
    {
        return Err(ExportError::Unsupported(format!(
            "loudness target {target} LUFS is outside the measurable range (−70…0)"
        )));
    }
    if let Some(ceiling) = options.true_peak_db
        && (!ceiling.is_finite() || ceiling > 0.0)
    {
        return Err(ExportError::Unsupported(format!(
            "true-peak ceiling {ceiling} dBTP must be finite and at most 0 dBTP"
        )));
    }
    let range = (
        project.in_point.unwrap_or(0.0).max(0.0),
        project.out_point.unwrap_or_else(|| project.duration()),
    );
    let total = range.1 - range.0;
    if total <= EPS {
        return Err(ExportError::Unsupported(
            "nothing to export: the in/out range is empty (and there are no clips)".into(),
        ));
    }
    let mut notes = Vec::new();
    let video = video_segments(project, range, &mut notes)?;
    let audio = if options.include_audio {
        build_audio_plan(project, range, total, options, &mut notes)?
    } else {
        None
    };
    if video.is_empty() && audio.is_none() {
        return Err(ExportError::Unsupported(
            "nothing to export: the timeline has no clips in the selected range".into(),
        ));
    }
    if video.is_empty() {
        notes.push(
            "no video clips in range: the picture is black for the whole export (pure-audio timelines export as black video plus audio; a WAV container is not offered)".into(),
        );
    }
    if audio.is_none() {
        if options.include_audio {
            notes.push("no audio clips in range: the export is silent".into());
        } else {
            notes.push("audio excluded by the export options: the export is silent".into());
        }
    }
    reencode_mix(project, ffmpeg, range, total, &video, audio, options, notes)
}

/// Builds the DSP audio render plan for the export range: every audio track
/// and its in-range audio clips, with clip gain, fades and curves, EQ, voice
/// isolation, and the track's mix controls.
fn build_audio_plan(
    project: &Project,
    range: (f64, f64),
    total: f64,
    options: &ExportOptions,
    notes: &mut Vec<String>,
) -> Result<Option<AudioRenderPlan>> {
    let mut tracks_plan: Vec<AudioTrackPlan> = Vec::new();
    let mut clip_count = 0usize;
    let mut any_eq = false;
    let mut any_duck = false;
    let mut any_speed = false;
    let mut any_voice = false;
    let any_solo = project.audio_tracks.iter().any(|track| track.solo);
    let audible: Vec<bool> = project
        .audio_tracks
        .iter()
        .map(|track| !track.muted && (!any_solo || track.solo))
        .collect();
    for (index, track) in project.audio_tracks.iter().enumerate() {
        let audible_track = audible[index];
        let mut clips_plan = Vec::new();
        let in_range_clips: Vec<_> = project
            .clips_on(track.id)
            .into_iter()
            .filter(|clip| in_range(clip, range).is_some())
            .collect();
        if !audible_track {
            if !in_range_clips.is_empty() {
                notes.push(format!(
                    "audio track A{} is {}: {} clip(s) skipped and not decoded",
                    index + 1,
                    if track.muted {
                        "muted"
                    } else {
                        "silenced by another track's solo"
                    },
                    in_range_clips.len()
                ));
            }
        } else {
            for clip in in_range_clips {
                let Some((seg_start, seg_end)) = in_range(clip, range) else {
                    continue;
                };
                // Clip-level mute (Magic's SetMute on a clip writes
                // `clip.other["muted"]`; a video clip's mute also silences
                // its linked sound): skipped and never decoded.
                let muted = clip
                    .other
                    .get("muted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || clip.link_id.is_some_and(|link| {
                        project.clips.iter().any(|other| {
                            other.id != clip.id
                                && other.link_id == Some(link)
                                && other
                                    .other
                                    .get("muted")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                        })
                    });
                if muted {
                    notes.push(format!(
                        "clip {} is muted: skipped and not decoded",
                        clip.id
                    ));
                    continue;
                }
                if clip.kind != ClipKind::Audio {
                    return Err(unsupported_clip(
                        clip.id,
                        &format!(
                            "is a {:?} clip sitting on an audio track; the project model does not put those there",
                            clip.kind
                        ),
                    ));
                }
                let Some(asset_id) = clip.asset_id else {
                    return Err(unsupported_clip(clip.id, "plays media but has no assetID"));
                };
                let Some(asset) = project.asset(asset_id) else {
                    return Err(unsupported_clip(
                        clip.id,
                        "references a missing asset (not in the project library)",
                    ));
                };
                if !Path::new(asset.url()).exists() {
                    return Err(unsupported_clip(
                        clip.id,
                        &format!("asset file does not exist: {}", asset.url()),
                    ));
                }
                if !(clip.speed.is_finite() && clip.speed > 0.0) {
                    return Err(unsupported_clip(
                        clip.id,
                        &format!("speed is {} (must be positive)", num(clip.speed)),
                    ));
                }
                if let Some(why) = unsupported_effects(clip) {
                    return Err(unsupported_clip(clip.id, why));
                }
                let eq = match &clip.eq {
                    // A typed equalizer is authoritative (even when switched
                    // off: no fallback to a stale legacy `other.eq`).
                    Some(e) => {
                        let converted = editroom_audio::Equalizer {
                            on: e.on,
                            cut_rumble: e.cut_rumble,
                            bass: e.bass,
                            mid: e.mid,
                            treble: e.treble,
                        }
                        .clamped();
                        converted.active().then_some(converted)
                    }
                    None => clip.other.get("eq").and_then(parse_equalizer),
                };
                if eq.is_some() {
                    any_eq = true;
                }
                let map_curve = |c: editroom_project::FadeCurve| match c {
                    editroom_project::FadeCurve::Linear => FadeCurve::Linear,
                    editroom_project::FadeCurve::EaseIn => FadeCurve::EaseIn,
                    editroom_project::FadeCurve::EaseOut => FadeCurve::EaseOut,
                    editroom_project::FadeCurve::Smooth => FadeCurve::Smooth,
                };
                let fade_in_curve = clip
                    .fade_in_curve
                    .map(map_curve)
                    .unwrap_or_else(|| parse_fade_curve(clip.other.get("fadeInCurve")));
                let fade_out_curve = clip
                    .fade_out_curve
                    .map(map_curve)
                    .unwrap_or_else(|| parse_fade_curve(clip.other.get("fadeOutCurve")));
                let voice_isolation = match &clip.voice_isolation {
                    Some(v) if v.on => Some(v.amount.clamp(0.0, 100.0)),
                    Some(_) => None,
                    None => clip
                        .other
                        .get("voiceIsolation")
                        .and_then(parse_voice_isolation),
                };
                if voice_isolation.is_some() {
                    any_voice = true;
                }
                if (clip.speed - 1.0).abs() > EPS {
                    any_speed = true;
                }
                clips_plan.push(AudioClipPlan {
                    path: asset.url().to_string(),
                    timeline_start: seg_start - range.0,
                    duration: seg_end - seg_start,
                    clip_start: clip.start - range.0,
                    clip_duration: clip.duration,
                    source_start: clip.source_start + (seg_start - clip.start) * clip.speed,
                    speed: clip.speed,
                    gain_db: clip.gain_db,
                    fade_in: clip.fade_in,
                    fade_out: clip.fade_out,
                    fade_in_curve,
                    fade_out_curve,
                    eq,
                    voice_isolation,
                });
                clip_count += 1;
            }
        }
        // Keep one entry per project track so duck-under indices stay stable;
        // an inaudible reference track is never ducked under (matches
        // CompositionBuilder: a muted/soloed reference lets the music back up).
        let duck_under = if audible_track {
            track.duck_under.and_then(|id| {
                project
                    .audio_tracks
                    .iter()
                    .position(|t| t.id == id)
                    .filter(|&target| target != index && audible[target])
            })
        } else {
            None
        };
        if duck_under.is_some() {
            any_duck = true;
        }
        tracks_plan.push(AudioTrackPlan {
            gain_db: track.gain_db,
            muted: track.muted,
            solo: track.solo,
            duck_under,
            duck_db: track.duck_db,
            clips: clips_plan,
        });
    }
    if clip_count == 0 {
        return Ok(None);
    }
    let ceiling = options.ceiling_db();
    if let Some(target) = options.loudness_lufs {
        notes.push(format!(
            "loudness target {target} LUFS: two-pass EBU R128 measure → gain + true-peak limiter (ceiling {ceiling} dBTP)"
        ));
    } else if any_eq {
        notes.push(format!(
            "equalizers can lift peaks: true-peak limiter engaged at {ceiling} dBTP"
        ));
    }
    if any_eq {
        notes.push("per-clip equalizers applied by the DSP mixer".into());
    }
    if any_duck {
        notes.push("duck-under (duckUnder/duckDB) applied by the DSP mixer".into());
    }
    if any_speed {
        notes.push(
            "audio speed != 1 is resampled by linear interpolation (tape: pitch follows speed; the original preserves pitch)"
                .into(),
        );
    }
    if any_voice {
        notes.push(
            "voice isolation substitute (spectral-subtraction denoise + polish; not Apple Voice Isolation) applied"
                .into(),
        );
    }
    notes.push(format!(
        "audio: {clip_count} clip(s) across {} audible track(s) decoded via editroom-media and mixed at 48 kHz stereo in Rust DSP",
        audible.iter().filter(|a| **a).count()
    ));
    Ok(Some(AudioRenderPlan {
        sample_rate: 48_000,
        channels: 2,
        total,
        target_lufs: options.loudness_lufs,
        true_peak_db: ceiling,
        force_limit: any_eq,
        tracks: tracks_plan,
    }))
}

/// Builds the DSP audio mix plan for `project` over `range` (when `None`,
/// the project's in/out points or the whole timeline) without the video
/// graph: the composed export path (render video + mix audio separately) uses
/// this to render the WAV it hands to ffmpeg. Validates the loudness/peak
/// options as `plan_with` does and returns the plan (`None` when there is no
/// audible audio in range or `include_audio` is false) with its notes.
pub fn audio_render_plan(
    project: &Project,
    options: &ExportOptions,
    range: Option<(f64, f64)>,
) -> Result<(Option<AudioRenderPlan>, Vec<String>)> {
    if project.fps <= 0.0 {
        return Err(ExportError::Unsupported(format!(
            "project fps is {} (must be positive)",
            num(project.fps)
        )));
    }
    if project.width == 0 || project.height == 0 {
        return Err(ExportError::Unsupported(format!(
            "project frame size is {}x{} (must be positive)",
            project.width, project.height
        )));
    }
    if let Some(target) = options.loudness_lufs
        && (!target.is_finite() || !(-70.0..=0.0).contains(&target))
    {
        return Err(ExportError::Unsupported(format!(
            "loudness target {target} LUFS is outside the measurable range (−70…0)"
        )));
    }
    if let Some(ceiling) = options.true_peak_db
        && (!ceiling.is_finite() || ceiling > 0.0)
    {
        return Err(ExportError::Unsupported(format!(
            "true-peak ceiling {ceiling} dBTP must be finite and at most 0 dBTP"
        )));
    }
    let range = range.unwrap_or((
        project.in_point.unwrap_or(0.0).max(0.0),
        project.out_point.unwrap_or_else(|| project.duration()),
    ));
    if !range.0.is_finite() || !range.1.is_finite() || range.1 <= range.0 {
        return Err(ExportError::Unsupported(
            "nothing to mix: the audio range is empty".into(),
        ));
    }
    let total = range.1 - range.0;
    let mut notes = Vec::new();
    if !options.include_audio {
        notes.push("audio excluded by the export options: the export is silent".into());
        return Ok((None, notes));
    }
    let plan = build_audio_plan(project, range, total, options, &mut notes)?;
    if plan.is_none() {
        notes.push("no audio clips in range: the export is silent".into());
    }
    Ok((plan, notes))
}

/// The `plan_with` re-encode: video clips laid out in sequence at the
/// project's frame rate, reframed/cropped to the output shape, and one
/// placeholder audio input filled by `export` with the rendered WAV.
#[allow(clippy::too_many_arguments)]
fn reencode_mix(
    project: &Project,
    ffmpeg: &Path,
    range: (f64, f64),
    total: f64,
    video: &[ClipSeg<'_>],
    audio_plan: Option<AudioRenderPlan>,
    options: &ExportOptions,
    mut notes: Vec<String>,
) -> Result<ExportPlan> {
    let fps = project.fps;
    let (width, height) = (project.width, project.height);
    let container = options.container;
    let available = encoders(ffmpeg)?;

    // The original's rate control (ExportSettings.videoBitrate): 0.2 bits
    // per pixel at the output size and frame rate for High, 0.085 for Web,
    // x0.62 for HEVC; VideoToolbox in constant quality (-q:v, calibrated),
    // libopenh264 at that bitrate with the same cap, the keyframe interval
    // 2 seconds (AVVideoMaxKeyFrameIntervalKey).
    let budget = ExportSettings {
        codec: options.codec,
        quality: options.quality,
        ..ExportSettings::default()
    }
    .video_bitrate(width, height, fps)
    .max(200_000);
    // The tier mapping lives in `options.rs` (shared with editroom-render).
    let keyint = crate::keyframe_interval(fps).to_string();
    let vt_quality = crate::videotoolbox_quality(options.codec, options.quality).to_string();
    let (encoder, encoder_args): (&str, Vec<String>) = match container {
        Container::Webm => {
            if options.codec == ExportCodec::Hevc {
                return Err(ExportError::Unsupported(
                    "HEVC export is not available for WebM: WebM carries VP9/VP8 only".into(),
                ));
            }
            if available.contains_key("libvpx-vp9") {
                let crf = crate::vp9_crf(options.quality).to_string();
                (
                    "libvpx-vp9",
                    vec![
                        "-c:v".to_string(),
                        "libvpx-vp9".to_string(),
                        "-b:v".to_string(),
                        "0".to_string(),
                        "-crf".to_string(),
                        crf,
                        "-row-mt".to_string(),
                        "1".to_string(),
                        "-pix_fmt".to_string(),
                        "yuv420p".to_string(),
                        "-g".to_string(),
                        keyint.clone(),
                    ],
                )
            } else if available.contains_key("libvpx") {
                (
                    "libvpx",
                    vec![
                        "-c:v".to_string(),
                        "libvpx".to_string(),
                        "-b:v".to_string(),
                        format!("{}k", budget / 1000),
                        "-pix_fmt".to_string(),
                        "yuv420p".to_string(),
                        "-g".to_string(),
                        keyint.clone(),
                    ],
                )
            } else {
                return Err(ExportError::Unsupported(format!(
                    "this ffmpeg (at {}) can encode neither libvpx-vp9 nor libvpx; \
                     WebM needs a VP8/VP9 encoder",
                    ffmpeg.display()
                )));
            }
        }
        _ if options.codec == ExportCodec::Hevc => {
            if available.contains_key("hevc_videotoolbox") {
                let mut args: Vec<String> = vec![
                    "-c:v".to_string(),
                    "hevc_videotoolbox".to_string(),
                    "-q:v".to_string(),
                    vt_quality.clone(),
                    "-pix_fmt".to_string(),
                    "yuv420p".to_string(),
                ];
                if let Some(tag) = crate::hevc_sample_entry_tag(container) {
                    args.extend(["-tag:v".to_string(), tag.to_string()]);
                }
                args.extend(["-g".to_string(), keyint.clone()]);
                ("hevc_videotoolbox", args)
            } else {
                return Err(ExportError::Unsupported(format!(
                    "HEVC export is not available: this ffmpeg (at {}) has no hevc_videotoolbox encoder \
                     (HEVC export uses Apple's VideoToolbox hardware encoder; the GPL libx265/x265 encoders \
                     are never linked or run)",
                    ffmpeg.display()
                )));
            }
        }
        _ => {
            if available.contains_key("h264_videotoolbox") {
                (
                    "h264_videotoolbox",
                    vec![
                        "-c:v".to_string(),
                        "h264_videotoolbox".to_string(),
                        "-q:v".to_string(),
                        vt_quality.clone(),
                        "-pix_fmt".to_string(),
                        "yuv420p".to_string(),
                        "-g".to_string(),
                        keyint.clone(),
                    ],
                )
            } else if available.contains_key("libopenh264") {
                // BSD software fallback; GPL libx264 is never auto-selected.
                let kbps = budget / 1000;
                (
                    "libopenh264",
                    vec![
                        "-c:v".to_string(),
                        "libopenh264".to_string(),
                        "-b:v".to_string(),
                        format!("{kbps}k"),
                        "-maxrate".to_string(),
                        format!("{kbps}k"),
                        "-bufsize".to_string(),
                        format!("{}k", kbps * 2),
                        "-pix_fmt".to_string(),
                        "yuv420p".to_string(),
                        "-g".to_string(),
                        keyint.clone(),
                    ],
                )
            } else {
                return Err(ExportError::Unsupported(format!(
                    "this ffmpeg (at {}) can encode neither h264_videotoolbox nor libopenh264; \
                     no H.264 encoder is available for re-encoding",
                    ffmpeg.display()
                )));
            }
        }
    };

    let include_audio = audio_plan.is_some() && options.include_audio;
    let audio_args: Option<(&str, String)> = if include_audio {
        match container {
            Container::Webm => {
                let mut picked = None;
                for candidate in ["libopus", "opus", "libvorbis", "vorbis"] {
                    if available.contains_key(candidate) {
                        picked = Some(candidate);
                        break;
                    }
                }
                match picked {
                    Some(name) => Some((name, "128k".to_string())),
                    None => {
                        return Err(ExportError::Unsupported(format!(
                            "this ffmpeg (at {}) has no Opus or Vorbis encoder; WebM needs one for audio",
                            ffmpeg.display()
                        )));
                    }
                }
            }
            // The original's AAC bitrate by quality tier.
            _ => Some((
                "aac",
                format!("{}k", crate::aac_bitrate_kbps(options.quality)),
            )),
        }
    } else {
        None
    };

    // Video: clip and gap elements covering [range.0, range.1], at the
    // project's own size (the reframe crop runs after concat). Boundaries
    // are rounded on the global timeline frame grid (`round(t*fps)`), so
    // rounding never accumulates across many clips.
    let mut elements: Vec<Element<'_>> = Vec::new();
    let mut cursor = range.0;
    for seg in video {
        if seg.start > cursor + EPS {
            elements.push(Element::Gap(seg.start - cursor));
        }
        elements.push(Element::Clip(seg));
        cursor = cursor.max(seg.end);
    }
    if range.1 > cursor + EPS {
        elements.push(Element::Gap(range.1 - cursor));
    }
    let frame_at = |t: f64| -> i64 { ((t - range.0) * fps).round() as i64 };
    let gap_spans: Vec<(f64, f64)> = elements
        .iter()
        .fold(
            (range.0, Vec::new()),
            |(cursor, mut spans), element| match element {
                Element::Gap(seconds) => {
                    spans.push((cursor, cursor + seconds));
                    (cursor + seconds, spans)
                }
                Element::Clip(seg) => (cursor.max(seg.end), spans),
            },
        )
        .1;
    let mut gap_index = 0usize;

    let mut command: Vec<String> = GLOBAL_ARGS.iter().map(|arg| arg.to_string()).collect();
    let mut graph: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut input_index = 0usize;

    for element in &elements {
        match element {
            Element::Clip(seg) => {
                let file = seg.asset_path(project).unwrap_or_default().to_string();
                command.push("-ss".into());
                command.push(num(seg.source_start));
                command.push("-t".into());
                command.push(num(seg.end - seg.start));
                command.push("-i".into());
                command.push(file);
                let mut chain = format!(
                    "[{input_index}:v]fps={},scale={width}:{height}:force_original_aspect_ratio=decrease,\
pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=yuv420p",
                    num(fps)
                );
                // Picture fades follow Clip.fadeGain(at:) on the clip's own
                // timeline span: shift PTS to timeline time for the fade
                // filters, then the trim resets it to zero.
                let fade_in = seg.clip.fade_in.clamp(0.0, seg.clip.duration.max(0.0));
                let fade_out = seg.clip.fade_out.clamp(0.0, seg.clip.duration.max(0.0));
                if fade_in > EPS || fade_out > EPS {
                    let in_curve = parse_fade_curve(seg.clip.other.get("fadeInCurve"));
                    let out_curve = parse_fade_curve(seg.clip.other.get("fadeOutCurve"));
                    if (fade_in > EPS && in_curve != editroom_audio::fade::FadeCurve::Linear)
                        || (fade_out > EPS && out_curve != editroom_audio::fade::FadeCurve::Linear)
                    {
                        notes.push(format!(
                            "clip {}: picture fade curves are applied as linear opacity (ffmpeg's fade filter has no curve option); audio fades honour the curves",
                            seg.clip.id
                        ));
                    }
                    chain.push_str(&format!(",setpts=PTS+{}/TB", num(seg.start)));
                    if fade_in > EPS {
                        chain.push_str(&format!(
                            ",fade=t=in:st={}:d={}",
                            num(seg.clip.start),
                            num(fade_in)
                        ));
                    }
                    if fade_out > EPS {
                        chain.push_str(&format!(
                            ",fade=t=out:st={}:d={}",
                            num(seg.clip.end() - fade_out),
                            num(fade_out)
                        ));
                    }
                }
                let seg_frames = (frame_at(seg.end) - frame_at(seg.start)).max(1) as u64;
                chain.push_str(&format!(
                    ",trim=end_frame={},setpts=PTS-STARTPTS[v{input_index}]",
                    seg_frames
                ));
                graph.push(chain);
                labels.push(format!("[v{input_index}]"));
                input_index += 1;
            }
            Element::Gap(_seconds) => {
                let (gap_start, gap_end) = gap_spans[gap_index];
                gap_index += 1;
                let gap_frames = (frame_at(gap_end) - frame_at(gap_start)).max(1) as u64;
                command.push("-f".into());
                command.push("lavfi".into());
                command.push("-i".into());
                command.push(format!(
                    "color=c=black:s={width}x{height}:r={}:d={}",
                    num(fps),
                    num(gap_frames as f64 / fps)
                ));
                graph.push(format!(
                    "[{input_index}:v]format=yuv420p,setsar=1[v{input_index}]"
                ));
                labels.push(format!("[v{input_index}]"));
                input_index += 1;
            }
        }
    }
    if labels.is_empty() {
        return Err(ExportError::Unsupported(
            "nothing to export: no picture to render".into(),
        ));
    }
    graph.push(format!(
        "{}concat=n={}:v=1:a=0[vout]",
        labels.concat(),
        labels.len()
    ));

    // Audio: the rendered WAV goes in as one more input; `export` fills
    // the placeholder in with the temporary file it writes.
    let audio_input_index = input_index;
    if include_audio {
        command.push("-i".into());
        command.push(AUDIO_INPUT_PLACEHOLDER.into());
    }

    // Reframing: scale to the canvas and crop around the chosen centre
    // (or just resize when the aspect is unchanged).
    let (rw, rh) = options.reframe.render_size(width, height);
    if options.reframe.crops(width, height) {
        let (cw, ch, ox, oy) = options.reframe.canvas_and_offset(width, height);
        graph.push(format!(
            "[vout]scale={cw}:{ch}:flags=lanczos,crop={rw}:{rh}:{ox}:{oy},setsar=1[vfinal]"
        ));
        notes.push(format!(
            "reframe: {} → {rw}x{rh}, crop centre ({}, {}) from {cw}x{ch} canvas at offset ({ox}, {oy})",
            options.reframe.shape.label(),
            num(options.reframe.center_x),
            num(options.reframe.center_y)
        ));
    } else {
        if (rw, rh) != (width, height) {
            notes.push(format!("resize: {width}x{height} → {rw}x{rh}"));
        }
        graph.push(format!(
            "[vout]scale={rw}:{rh}:flags=lanczos,setsar=1[vfinal]"
        ));
    }

    command.push("-filter_complex".into());
    command.push(graph.join(";"));
    command.push("-map".into());
    command.push("[vfinal]".into());
    if include_audio {
        command.push("-map".into());
        command.push(format!("{audio_input_index}:a"));
    }
    for arg in encoder_args {
        command.push(arg);
    }
    if let Some((codec, bitrate)) = audio_args.as_ref() {
        command.push("-c:a".into());
        command.push((*codec).into());
        command.push("-b:a".into());
        command.push(bitrate.clone());
    }
    if matches!(container, Container::Mp4 | Container::Mov) {
        command.push("-movflags".into());
        command.push("+faststart".into());
    }
    notes.push(format!(
        "re-encode: video {encoder} ({:?}, {:?}), audio {}, {rw}x{rh} @ {} fps, container {}",
        options.codec,
        options.quality,
        audio_args
            .as_ref()
            .map(|(codec, bitrate)| format!("{codec} {bitrate}"))
            .unwrap_or_else(|| "none".into()),
        num(fps),
        container.extension()
    ));
    Ok(ExportPlan {
        strategy: Strategy::Reencode {
            video_encoder: encoder.to_string(),
        },
        range,
        total,
        command,
        notes,
        audio: audio_plan,
    })
}

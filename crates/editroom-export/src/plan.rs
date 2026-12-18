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

use editroom_project::{Clip, ClipKind, Project};

use crate::error::{ExportError, Result, unsupported_clip};
use crate::ffmpeg::{encoders, ffprobe};

/// How the export produces its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Strategy {
    /// Remux the source's own packets (`-c copy`): instant, no quality loss.
    StreamCopy,
    /// Decode and encode again. `video_encoder` is the ffmpeg encoder name
    /// the plan picked (`h264_videotoolbox` on macOS, `libx264` when the
    /// machine's ffmpeg has no VideoToolbox encoder).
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
fn in_range(clip: &Clip, range: (f64, f64)) -> Option<(f64, f64)> {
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
    let (encoder, encoder_args): (&str, Vec<&str>) = if available.contains_key("h264_videotoolbox")
    {
        (
            "h264_videotoolbox",
            vec![
                "-c:v",
                "h264_videotoolbox",
                "-q:v",
                "65",
                "-pix_fmt",
                "yuv420p",
            ],
        )
    } else if available.contains_key("libx264") {
        (
            "libx264",
            vec![
                "-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p",
            ],
        )
    } else {
        return Err(ExportError::Unsupported(format!(
            "this ffmpeg (at {}) can encode neither h264_videotoolbox nor libx264; \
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

    // Video: clip and gap elements covering [range.0, range.1].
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
                // Picture fades (the original fades a video layer's opacity,
                // `TimelineCompositor.swift:107`), relative to the in-range
                // slice.
                let span = seg.end - seg.start;
                if seg.clip.fade_in > EPS {
                    chain.push_str(&format!(
                        ",fade=t=in:st=0:d={}",
                        num(seg.clip.fade_in.min(span))
                    ));
                }
                if seg.clip.fade_out > EPS {
                    chain.push_str(&format!(
                        ",fade=t=out:st={}:d={}",
                        num(span - seg.clip.fade_out.min(span)),
                        num(seg.clip.fade_out.min(span))
                    ));
                }
                chain.push_str(&format!(
                    ",trim=end_frame={},setpts=PTS-STARTPTS[v{input_index}]",
                    frames(span, fps)
                ));
                graph.push(chain);
                labels.push(format!("[v{input_index}]"));
                input_index += 1;
            }
            Element::Gap(seconds) => {
                let frames = frames(*seconds, fps);
                command.push("-f".into());
                command.push("lavfi".into());
                command.push("-i".into());
                command.push(format!(
                    "color=c=black:s={width}x{height}:r={}:d={}",
                    num(fps),
                    num(frames as f64 / fps)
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
        command.push(arg.into());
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
    })
}

/// The frame count a span occupies at `fps`, at least one.
fn frames(seconds: f64, fps: f64) -> u64 {
    ((seconds * fps).round() as i64).max(1) as u64
}

/// One slot in the output video sequence: a clip, or black between clips.
enum Element<'a> {
    Clip(&'a ClipSeg<'a>),
    Gap(f64),
}

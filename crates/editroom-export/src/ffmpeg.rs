//! Finding ffmpeg, probing media files with ffprobe, and asking ffmpeg which
//! encoders it carries.
//!
//! Binary lookup follows the original `FFmpeg.binary`
//! (`Editroom/Engine/MediaStore.swift:805–812`): the app's own bundled copy
//! first (here: next to this program's executable), then the Homebrew and
//! system locations.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::error::{ExportError, Result};

/// A decoded stream of a media file, as `ffprobe` reported it.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamSummary {
    /// `video` or `audio` (ffprobe's `codec_type`; anything else is skipped).
    pub kind: String,
    /// Codec short name, e.g. `h264`, `hevc`, `aac`.
    pub codec: String,
    /// Video only.
    pub width: Option<u32>,
    /// Video only.
    pub height: Option<u32>,
    /// Video only: average frame rate in frames per second.
    pub fps: Option<f64>,
    /// Audio only, in Hz.
    pub sample_rate: Option<u32>,
    /// Audio only.
    pub channels: Option<u16>,
    /// Seconds; the stream's own duration when ffprobe knows one.
    pub duration: Option<f64>,
}

/// What `ffprobe` says about a media file: container, duration, streams.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaSummary {
    /// ffprobe's `format_name`, e.g. `mov,mp4,m4a,3gp,3g2,mj2`.
    pub format: String,
    /// Container duration in seconds (0.0 when ffprobe reports none).
    pub duration: f64,
    /// One entry per video/audio stream, in file order.
    pub streams: Vec<StreamSummary>,
}

/// Whether `path` names an existing file we are allowed to execute
/// (`FileManager.isExecutableFile` in the original).
pub(crate) fn is_executable(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        }
        _ => false,
    }
}

/// Finds an `ffmpeg` to run, in the original's order: next to this program
/// (standing in for the original's bundled copy), then `/opt/homebrew/bin`,
/// `/usr/local/bin` and `/usr/bin` (`MediaStore.swift:805–812`).
pub fn locate_ffmpeg() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("ffmpeg"));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/ffmpeg"));
    candidates.push(PathBuf::from("/usr/local/bin/ffmpeg"));
    candidates.push(PathBuf::from("/usr/bin/ffmpeg"));
    candidates.into_iter().find(|p| is_executable(p))
}

/// The `ffprobe` that ships with `ffmpeg`: same folder as the ffmpeg binary.
fn ffprobe_path(ffmpeg: &Path) -> Result<PathBuf> {
    let probe = ffmpeg
        .parent()
        .map(|dir| dir.join("ffprobe"))
        .unwrap_or_else(|| PathBuf::from("ffprobe"));
    if is_executable(&probe) {
        Ok(probe)
    } else {
        Err(ExportError::Probe(format!(
            "ffprobe not found next to ffmpeg at {}",
            probe.display()
        )))
    }
}

/// Reads a media file with `ffprobe`: container name, duration and one
/// [`StreamSummary`] per video/audio stream.
pub fn ffprobe(file: &Path, ffmpeg: &Path) -> Result<MediaSummary> {
    let probe = ffprobe_path(ffmpeg)?;
    let output = Command::new(&probe)
        .arg("-v")
        .arg("error")
        .arg("-print_format")
        .arg("json")
        .arg("-show_format")
        .arg("-show_streams")
        .arg(file)
        .output()
        .map_err(|err| ExportError::Probe(format!("running {} failed: {err}", probe.display())))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ExportError::Probe(format!(
            "{} failed on {}: {}",
            probe.display(),
            file.display(),
            stderr.trim_end()
        )));
    }
    let json: Value = serde_json::from_slice(&output.stdout).map_err(|err| {
        ExportError::Probe(format!(
            "{} printed unreadable JSON: {err}",
            probe.display()
        ))
    })?;
    parse_probe(&json).ok_or_else(|| {
        ExportError::Probe(format!("{} printed no usable ffprobe JSON", file.display()))
    })
}

/// Shapes ffprobe's JSON into a [`MediaSummary`].
fn parse_probe(json: &Value) -> Option<MediaSummary> {
    let format = json.get("format")?;
    let format_name = format.get("format_name")?.as_str()?.to_string();
    let duration = format
        .get("duration")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let mut streams = Vec::new();
    for stream in json.get("streams")?.as_array()? {
        let kind = stream.get("codec_type")?.as_str()?;
        if kind != "video" && kind != "audio" {
            continue;
        }
        let codec = stream.get("codec_name").unwrap_or(&Value::Null);
        let fps = stream
            .get("avg_frame_rate")
            .and_then(Value::as_str)
            .and_then(parse_rational)
            .filter(|rate| *rate > 0.0)
            .or_else(|| {
                stream
                    .get("r_frame_rate")
                    .and_then(Value::as_str)
                    .and_then(parse_rational)
                    .filter(|rate| *rate > 0.0)
            });
        streams.push(StreamSummary {
            kind: kind.to_string(),
            codec: codec.as_str().unwrap_or_default().to_string(),
            width: stream
                .get("width")
                .and_then(Value::as_u64)
                .map(|v| v as u32),
            height: stream
                .get("height")
                .and_then(Value::as_u64)
                .map(|v| v as u32),
            fps: if kind == "video" { fps } else { None },
            sample_rate: stream
                .get("sample_rate")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u32>().ok()),
            channels: stream
                .get("channels")
                .and_then(Value::as_u64)
                .map(|v| v as u16),
            duration: stream
                .get("duration")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<f64>().ok()),
        });
    }
    Some(MediaSummary {
        format: format_name,
        duration,
        streams,
    })
}

/// Parses ffprobe's frame-rate rationals (`30/1`, `30000/1001`).
fn parse_rational(text: &str) -> Option<f64> {
    let (num, den) = text.split_once('/')?;
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    if den == 0.0 {
        return None;
    }
    Some(num / den)
}

/// The codecs ffmpeg can encode, as a set of encoder names (the first word
/// of each line of `-encoders` output).
pub fn encoders(ffmpeg: &Path) -> Result<BTreeMap<String, ()>> {
    let output = Command::new(ffmpeg)
        .arg("-hide_banner")
        .arg("-encoders")
        .output()
        .map_err(ExportError::Io)?;
    let mut names = BTreeMap::new();
    if output.status.success() {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            // e.g. " V....D h264_videotoolbox  VideoToolbox H.264 Encoder ..."
            let mut fields = line.split_whitespace();
            if let (Some(_flags), Some(name)) = (fields.next(), fields.next()) {
                names.insert(name.to_string(), ());
            }
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_summary_parses_shapes() {
        // A trimmed-down real ffprobe document.
        let json: Value = serde_json::from_str(
            r#"{"format":{"format_name":"mov,mp4","duration":"4.0"},
                "streams":[
                  {"codec_type":"video","codec_name":"h264","width":320,"height":240,
                   "avg_frame_rate":"30/1","duration":"4.0"},
                  {"codec_type":"audio","codec_name":"aac","sample_rate":"48000",
                   "channels":2,"duration":"3.989333"},
                  {"codec_type":"data","codec_name":"bin_data"}]}"#,
        )
        .expect("probe json");
        let summary = parse_probe(&json).expect("summary");
        assert_eq!(summary.format, "mov,mp4");
        assert!((summary.duration - 4.0).abs() < 1e-9);
        assert_eq!(summary.streams.len(), 2, "data streams are skipped");
        let video = &summary.streams[0];
        assert_eq!(video.codec, "h264");
        assert_eq!(video.width, Some(320));
        assert_eq!(video.fps, Some(30.0));
        let audio = &summary.streams[1];
        assert_eq!(audio.sample_rate, Some(48000));
        assert_eq!(audio.channels, Some(2));
        assert_eq!(audio.fps, None, "audio streams carry no fps");
    }

    #[test]
    fn rational_parsing_rejects_zero_denominator() {
        assert_eq!(parse_rational("30000/1001"), Some(30000.0 / 1001.0));
        assert_eq!(parse_rational("0/0"), None);
        assert_eq!(parse_rational("30"), None);
    }
}

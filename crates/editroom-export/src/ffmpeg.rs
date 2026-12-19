//! Finding ffmpeg, probing media files with ffprobe, and asking ffmpeg which
//! encoders it carries.
//!
//! Binary lookup follows the original `FFmpeg.binary`
//! (`Editroom/Engine/MediaStore.swift:805–812`): the app's own bundled copy
//! first (here: next to this program's executable), then the Homebrew and
//! system locations, and finally the `PATH` entries (on Windows the
//! executable is `ffmpeg.exe` / `ffprobe.exe` and `PATH` is where an install
//! lives).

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
/// (standing in for the original's bundled copy), then the platform's
/// well-known locations (`/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`;
/// `MediaStore.swift:805–812`), then the `PATH` entries.
///
/// On Windows the executable is `ffmpeg.exe` (a bare `ffmpeg` is accepted
/// too), there are no Homebrew/system directories, and `PATH` (separated by
/// `;`) is the place a machine install shows up — `C:\ffmpeg\bin` and the
/// like; `scripts/package-windows.ps1` copies `ffmpeg.exe` next to
/// `Editroom.exe`, which the first candidate picks up. The Unix order of the
/// original's four locations is unchanged; `PATH` is a new last resort on
/// every platform, and only its absolute entries count.
pub fn locate_ffmpeg() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let path_var = std::env::var_os("PATH");
    let search_path = split_search_path(
        &path_var.unwrap_or_default().to_string_lossy(),
        cfg!(windows),
    );
    let known = known_install_dirs(cfg!(windows));
    ffmpeg_candidates(exe_dir.as_deref(), cfg!(windows), &known, &search_path)
        .into_iter()
        .find(|p| is_executable(p))
}

/// The names an ffmpeg executable has on this platform, most specific first.
fn ffmpeg_names(windows: bool) -> &'static [&'static str] {
    if windows {
        &["ffmpeg.exe", "ffmpeg"]
    } else {
        &["ffmpeg"]
    }
}

/// The well-known directories the original checks (`MediaStore.swift:805–812`).
/// Windows has no such convention: an install there is on `PATH`, or bundled
/// next to the program.
fn known_install_dirs(windows: bool) -> Vec<PathBuf> {
    if windows {
        Vec::new()
    } else {
        vec![
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/bin"),
        ]
    }
}

/// Splits a `PATH` value on the platform's separator (`;` on Windows, `:` on
/// Unix), dropping empty entries, the quotes Windows allows around an entry
/// (`"C:\Program Files\ffmpeg\bin"`), and relative entries (`.`, `bin`,
/// `..\bin`): the program can run with any project folder as its working
/// directory, so a relative `PATH` entry would let a file next to the user's
/// media be executed.
fn split_search_path(raw: &str, windows: bool) -> Vec<PathBuf> {
    let separator = if windows { ';' } else { ':' };
    raw.split(separator)
        .map(|entry| entry.trim().trim_matches('"'))
        .filter(|entry| !entry.is_empty() && is_absolute_path_entry(entry, windows))
        .map(PathBuf::from)
        .collect()
}

/// Whether a `PATH` entry is absolute on the named platform. Judged from the
/// spelling (not the host's `Path::is_absolute`) so the Windows rules are
/// testable on a Unix host: `C:\bin`, `C:/bin`, `\\server\share` and
/// `/bin` count on Windows; only `/bin` on Unix.
fn is_absolute_path_entry(entry: &str, windows: bool) -> bool {
    if entry.starts_with('/') {
        return true;
    }
    if !windows {
        return false;
    }
    let bytes = entry.as_bytes();
    // Drive letter followed by a separator: `C:\` or `C:/`.
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    // UNC path: `\\server\share` or `//server/share`.
    (entry.starts_with("\\\\") || entry.starts_with("//")) && entry.len() > 2
}

/// Candidate ffmpeg paths, in lookup order: the program's own folder, the
/// well-known directories, then the `PATH` entries. Pure so the Windows
/// naming and `PATH` split are testable on any host.
fn ffmpeg_candidates(
    exe_dir: Option<&Path>,
    windows: bool,
    known_dirs: &[PathBuf],
    search_path: &[PathBuf],
) -> Vec<PathBuf> {
    let names = ffmpeg_names(windows);
    let mut out = Vec::new();
    if let Some(dir) = exe_dir {
        out.extend(names.iter().map(|name| dir.join(name)));
    }
    for dir in known_dirs.iter().chain(search_path.iter()) {
        out.extend(names.iter().map(|name| dir.join(name)));
    }
    out
}

/// The `ffprobe` that ships with `ffmpeg`: same folder and same executable
/// suffix (`ffmpeg.exe` → `ffprobe.exe`, `ffmpeg` → `ffprobe`).
fn ffprobe_sibling(ffmpeg: &Path) -> PathBuf {
    let name = ffmpeg
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let bytes = name.as_bytes();
    let probe = if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe") {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    match ffmpeg.parent() {
        Some(dir) => dir.join(probe),
        None => PathBuf::from(probe),
    }
}

/// The `ffprobe` that ships with `ffmpeg`: same folder as the ffmpeg binary.
fn ffprobe_path(ffmpeg: &Path) -> Result<PathBuf> {
    let probe = ffprobe_sibling(ffmpeg);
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

    #[test]
    fn unix_candidates_keep_the_original_order_and_no_exe_suffix() {
        let candidates = ffmpeg_candidates(
            Some(Path::new("/app/bin")),
            false,
            &known_install_dirs(false),
            &split_search_path("/opt/tools/bin:/usr/local/bin", false),
        );
        let shown: Vec<&str> = candidates
            .iter()
            .map(|p| p.to_str().expect("utf-8"))
            .collect();
        assert_eq!(
            shown,
            [
                "/app/bin/ffmpeg",
                "/opt/homebrew/bin/ffmpeg",
                "/usr/local/bin/ffmpeg",
                "/usr/bin/ffmpeg",
                "/opt/tools/bin/ffmpeg",
                "/usr/local/bin/ffmpeg",
            ]
        );
    }

    #[test]
    fn windows_candidates_look_for_exe_beside_the_program_and_on_path() {
        // A Windows machine: Unix prefixes are not consulted; the program's
        // folder and the `;`-separated PATH are. Forward slashes stand for
        // either separator (Windows accepts both; the expectations are
        // normalised so the test means the same on a Unix host). Every entry
        // here is absolute (`C:/...`).
        let search = split_search_path(
            "C:/ffmpeg/bin;\"C:/Program Files/ffmpeg/bin\";;C:/Windows/System32;",
            true,
        );
        let candidates = ffmpeg_candidates(
            Some(Path::new("C:/Program Files/Editroom")),
            true,
            &known_install_dirs(true),
            &search,
        );
        let shown: Vec<String> = candidates
            .iter()
            .map(|p| p.to_str().expect("utf-8").replace('\\', "/"))
            .collect();
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        assert_eq!(
            shown,
            [
                "C:/Program Files/Editroom/ffmpeg.exe",
                "C:/Program Files/Editroom/ffmpeg",
                "C:/ffmpeg/bin/ffmpeg.exe",
                "C:/ffmpeg/bin/ffmpeg",
                "C:/Program Files/ffmpeg/bin/ffmpeg.exe",
                "C:/Program Files/ffmpeg/bin/ffmpeg",
                "C:/Windows/System32/ffmpeg.exe",
                "C:/Windows/System32/ffmpeg",
            ],
            "no Unix prefixes, no empty PATH entry, quotes stripped"
        );
        assert!(
            shown.iter().all(|p| !p.starts_with('/')),
            "no /opt/homebrew or /usr/bin on Windows"
        );
    }

    #[test]
    fn relative_path_entries_are_dropped() {
        // Unix: only entries starting with '/'.
        assert_eq!(
            split_search_path("./bin:bin:/opt/ffmpeg/bin:../tools:/usr/local/bin:", false),
            vec![
                PathBuf::from("/opt/ffmpeg/bin"),
                PathBuf::from("/usr/local/bin")
            ]
        );
        // Windows: drive-letter and UNC entries count; '.', 'bin' and a
        // relative '..\\ffmpeg\\bin' do not.
        assert_eq!(
            split_search_path(
                ".;bin;C:\\ffmpeg\\bin;C:/tools;;\\\\server\\share\\bin;..\\ffmpeg\\bin",
                true
            ),
            vec![
                PathBuf::from("C:\\ffmpeg\\bin"),
                PathBuf::from("C:/tools"),
                PathBuf::from("\\\\server\\share\\bin")
            ]
        );
        // A bare drive ('C:ffmpeg') is relative to that drive's cwd.
        assert!(split_search_path("C:ffmpeg", true).is_empty());
    }

    #[test]
    fn ffprobe_sibling_keeps_the_executable_suffix() {
        assert_eq!(
            ffprobe_sibling(Path::new("/opt/ffmpeg/bin/ffmpeg")),
            PathBuf::from("/opt/ffmpeg/bin/ffprobe")
        );
        // Windows paths with forward slashes parse the same on every host;
        // Windows also accepts `\` as a separator.
        assert_eq!(
            ffprobe_sibling(Path::new("C:/tools/ffmpeg/bin/ffmpeg.exe")),
            PathBuf::from("C:/tools/ffmpeg/bin/ffprobe.exe")
        );
        assert_eq!(
            ffprobe_sibling(Path::new("C:/tools/FFMPEG.EXE")),
            PathBuf::from("C:/tools/ffprobe.exe")
        );
        // A dot in the name is not an executable suffix.
        assert_eq!(
            ffprobe_sibling(Path::new("/opt/ffmpeg-8.1/ffmpeg")),
            PathBuf::from("/opt/ffmpeg-8.1/ffprobe")
        );
        assert_eq!(
            ffprobe_sibling(Path::new("ffmpeg")),
            PathBuf::from("ffprobe")
        );
    }
}

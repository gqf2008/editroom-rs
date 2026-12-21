//! Composed export: render every frame with the CPU [`Compositor`] and pipe
//! raw BGRA frames into an `ffmpeg` subprocess that encodes them into mp4,
//! mov, mkv (H.264) or webm (VP9/VP8). An optional pre-mixed 32-bit float WAV
//! (rendered by `editroom-export`'s DSP audio stage) is muxed as the audio
//! stream; frames can be reframed to another output size at the same time.
//!
//! Process discipline, as `editroom-export` does it:
//! - the output is written to a fresh temporary file beside the destination
//!   and renamed over the destination only after ffmpeg exits 0 (atomic on
//!   the same filesystem); a failed, cancelled or panicking run removes the
//!   temporary and leaves an existing destination untouched;
//! - an existing destination is refused unless [`ExportOptions::overwrite`]
//!   is set, and the output may never equal an input media path, a
//!   protected path (e.g. the project file), or the destination itself is
//!   checked before anything is spawned;
//! - cancellation is checked before every frame and the child is killed and
//!   reaped on abort (a drop guard also kills and reaps on panic, including a
//!   panic inside the progress callback);
//! - ffmpeg's stderr is drained on its own thread so a chatty encoder cannot
//!   wedge the pipe; the error message carries what ffmpeg said.
//!
//! Encoder selection for H.264/HEVC containers: `h264_videotoolbox` then
//! `libopenh264` (BSD) for H.264; `hevc_videotoolbox` for HEVC (a machine
//! without it reports HEVC as unavailable — the GPL `libx264`/`libx265` and
//! `x265` encoders are never selected or run). WebM uses `libvpx-vp9` →
//! `libvpx` and `libopus` → `opus` → `libvorbis` → `vorbis`. The quality
//! tier maps to each encoder's rate control (VideoToolbox constant quality,
//! libopenh264 bitrate/cap) and the audio bitrate (AAC 256k/160k); see
//! [`RateControl`]. The crate never links FFmpeg or any encoder itself;
//! ffmpeg is a subprocess.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use editroom_project::{ExportCodec, ExportQuality, ExportSettings};

use crate::compositor::{Compositor, FrameProvider};
use crate::error::{RenderError, Result};
use crate::frame::{Frame, mean_abs_diff};
use crate::spec::{
    Container, ExportOptions, ExportProgress, ExportReport, LayerSource, RenderSpec,
    validate_render_spec,
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Timeout for the `ffmpeg -encoders` capability query.
const ENCODER_QUERY_TIMEOUT: Duration = Duration::from_secs(10);

/// The timeline time sampled for output frame `index`: `index / fps` plus
/// the original compositor's 0.1 ms nudge (`TimelineCompositor.swift:249`,
/// `compositionTime + 1e-4`).
pub fn frame_time(index: u64, fps: f64) -> f64 {
    index as f64 / fps + 1e-4
}

/// Runs a command with piped stdout/stderr and a timeout; on timeout the
/// child is killed and reaped and an [`RenderError::Export`] naming the
/// program is returned. Used for short capability queries (`-encoders`) so a
/// hung helper can never block an export forever.
fn run_with_timeout(
    program: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| RenderError::Export(format!("running {}: {e}", program.display())))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    return Err(RenderError::Export(format!(
                        "{} {} timed out after {:.1}s",
                        program.display(),
                        args.join(" "),
                        timeout.as_secs_f64()
                    )));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(RenderError::Export(format!(
                    "waiting for {}: {error}",
                    program.display()
                )));
            }
        }
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    Ok((status, stdout, stderr))
}

fn query_encoders(ffmpeg: &Path, timeout: Duration, kind: char) -> Result<Vec<String>> {
    let (status, stdout, stderr) =
        run_with_timeout(ffmpeg, &["-hide_banner", "-encoders"], timeout)?;
    if !status.success() {
        return Err(RenderError::Export(format!(
            "{} -encoders failed: {}",
            ffmpeg.display(),
            String::from_utf8_lossy(&stderr).trim_end()
        )));
    }
    let mut names = Vec::new();
    for line in String::from_utf8_lossy(&stdout).lines() {
        let mut fields = line.split_whitespace();
        if let (Some(flags), Some(name)) = (fields.next(), fields.next())
            && flags.len() == 6
            && flags.starts_with(kind)
        {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// Lists the video encoders the given ffmpeg has (first word of each
/// `-encoders` line after the flag field), bounded by a timeout.
pub fn available_encoders(ffmpeg: &Path) -> Result<Vec<String>> {
    query_encoders(ffmpeg, ENCODER_QUERY_TIMEOUT, 'V')
}

/// Lists the audio encoders the given ffmpeg has, bounded by a timeout.
pub fn available_audio_encoders(ffmpeg: &Path) -> Result<Vec<String>> {
    query_encoders(ffmpeg, ENCODER_QUERY_TIMEOUT, 'A')
}

/// Codec and quality tier for the composed export: the export sheet's
/// `codec` and `quality` (`editroom_project::ExportCodec` /
/// `ExportQuality`). The quality maps to each encoder's rate control the
/// way the original `ExportSettings.videoBitrate` does — a bitrate budget
/// of 0.2 bits per pixel at the output size and frame rate for High,
/// 0.085 for Web, x0.62 for HEVC — with VideoToolbox encoding in constant
/// quality mode (`-q:v`, calibrated against that budget), libopenh264 at
/// the bitrate itself with that cap, the original's audio bitrates
/// (AAC 256k High / 160k Web) and its 2-second keyframe interval.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RateControl {
    pub codec: ExportCodec,
    pub quality: ExportQuality,
}

impl RateControl {
    pub fn new(codec: ExportCodec, quality: ExportQuality) -> RateControl {
        RateControl { codec, quality }
    }
}

/// The rate control with the geometry the bitrate budget needs.
#[derive(Clone, Copy, Debug)]
struct EncoderRate {
    control: RateControl,
    width: u32,
    height: u32,
    fps: f64,
}

/// The original's bitrate budget for the output (`ExportSettings.video_bitrate`),
/// at least 200 kbit/s (the software fallback's floor).
fn bitrate_budget(rate: &EncoderRate, hevc: bool) -> u64 {
    let settings = ExportSettings {
        codec: if hevc {
            ExportCodec::Hevc
        } else {
            ExportCodec::H264
        },
        quality: rate.control.quality,
        ..ExportSettings::default()
    };
    settings
        .video_bitrate(rate.width, rate.height, rate.fps)
        .max(200_000)
}

/// The encoder arguments for one video encoder name at a rate control: the
/// keyframe interval is the original's 2 seconds
/// (`AVVideoMaxKeyFrameIntervalKey = fps x 2`), VideoToolbox encodes in
/// constant-quality mode (`-q:v`), libopenh264 at the bitrate budget with
/// that cap and a 2 s buffer, libvpx at a CRF that follows the tier.
fn video_encoder_args(name: &str, container: Container, rate: &EncoderRate) -> Vec<String> {
    let keyint = editroom_export::keyframe_interval(rate.fps);
    let mut args: Vec<String> = Vec::new();
    match name {
        "h264_videotoolbox" | "hevc_videotoolbox" => {
            let codec = if name == "hevc_videotoolbox" {
                ExportCodec::Hevc
            } else {
                ExportCodec::H264
            };
            args.extend(["-c:v".to_string(), name.to_string()]);
            args.extend([
                "-q:v".to_string(),
                editroom_export::videotoolbox_quality(codec, rate.control.quality).to_string(),
            ]);
            args.extend(["-pix_fmt".to_string(), "yuv420p".to_string()]);
            if name == "hevc_videotoolbox"
                && let Some(tag) = editroom_export::hevc_sample_entry_tag(match container {
                    Container::Mp4 => editroom_export::Container::Mp4,
                    Container::Mov => editroom_export::Container::Mov,
                    Container::Mkv => editroom_export::Container::Mkv,
                    Container::Webm => editroom_export::Container::Webm,
                })
            {
                // The 'hvc1' sample entry (not 'hev1') is what QuickTime and
                // Safari play in mp4/mov.
                args.extend(["-tag:v".to_string(), tag.to_string()]);
            }
        }
        "libopenh264" => {
            let kbps = bitrate_budget(rate, false) / 1000;
            args.extend([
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
            ]);
        }
        "libvpx-vp9" => {
            args.extend([
                "-c:v".to_string(),
                "libvpx-vp9".to_string(),
                "-b:v".to_string(),
                "0".to_string(),
                "-crf".to_string(),
                editroom_export::vp9_crf(rate.control.quality).to_string(),
                "-row-mt".to_string(),
                "1".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
        }
        "libvpx" => {
            let kbps = bitrate_budget(rate, false) / 1000;
            args.extend([
                "-c:v".to_string(),
                "libvpx".to_string(),
                "-b:v".to_string(),
                format!("{kbps}k"),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
        }
        _ => args.extend(["-pix_fmt".to_string(), "yuv420p".to_string()]),
    }
    args.extend(["-g".to_string(), keyint.to_string()]);
    args
}

/// The encoders allowed per container. GPL encoders (`libx264`, `libx265`,
/// `x265`) are never on any list.
fn allowed_encoders(container: Container) -> &'static [&'static str] {
    if container.is_webm() {
        &["libvpx-vp9", "libvpx"]
    } else {
        &["h264_videotoolbox", "libopenh264", "hevc_videotoolbox"]
    }
}

fn encoder_unavailable(ffmpeg: &Path, name: &str) -> String {
    if name == "hevc_videotoolbox" {
        format!(
            "HEVC export is not available: {} has no hevc_videotoolbox encoder (HEVC export uses Apple's VideoToolbox hardware encoder; the GPL libx265/x265 encoders are never linked or run)",
            ffmpeg.display()
        )
    } else {
        format!(
            "requested encoder {name} is not available in {}",
            ffmpeg.display()
        )
    }
}

fn encoder_args_for(name: &str, container: Container, rate: &EncoderRate) -> Result<Vec<String>> {
    let allowed = allowed_encoders(container);
    if !allowed.contains(&name) {
        if name == "hevc_videotoolbox" || name == "libx265" || name == "x265" {
            return Err(RenderError::Export(format!(
                "encoder {name} is not allowed for {} (allowed: {}); the GPL x265 encoders are never used",
                container.extension(),
                allowed.join(", ")
            )));
        }
        return Err(RenderError::Export(format!(
            "encoder {name} is not allowed for {} (allowed: {})",
            container.extension(),
            allowed.join(", ")
        )));
    }
    Ok(video_encoder_args(name, container, rate))
}

/// Picks the video encoder for `container`: the explicit `preferred` name
/// when given (must be available and allowed), else the first available in
/// the original's order for the codec — H.264: `h264_videotoolbox` →
/// `libopenh264`; HEVC: `hevc_videotoolbox` only (a machine without it
/// reports HEVC as unavailable: no GPL x265 is ever used) — and
/// `libvpx-vp9` → `libvpx` for webm.
pub fn select_encoder_for(
    ffmpeg: &Path,
    container: Container,
    preferred: Option<&str>,
    rate: &RateControl,
    width: u32,
    height: u32,
    fps: f64,
) -> Result<(String, Vec<String>)> {
    if rate.codec == ExportCodec::Hevc && container.is_webm() {
        return Err(RenderError::Export(format!(
            "HEVC export is not available for {}: WebM carries VP9/VP8 only",
            container.extension()
        )));
    }
    let available = available_encoders(ffmpeg)?;
    let choose = |name: &str| available.iter().any(|e| e == name);
    let encode_rate = EncoderRate {
        control: *rate,
        width,
        height,
        fps,
    };
    let order: &[&str] = if container.is_webm() {
        &["libvpx-vp9", "libvpx"]
    } else if rate.codec == ExportCodec::Hevc {
        &["hevc_videotoolbox"]
    } else {
        &["h264_videotoolbox", "libopenh264"]
    };
    let encoder = match preferred {
        Some(name) => {
            let allowed = allowed_encoders(container);
            if !allowed.contains(&name) {
                if matches!(name, "hevc_videotoolbox" | "libx265" | "x265") {
                    return Err(RenderError::Export(format!(
                        "encoder {name} is not allowed for {} (allowed: {}); the GPL x265 encoders are never used",
                        container.extension(),
                        allowed.join(", ")
                    )));
                }
                return Err(RenderError::Export(format!(
                    "encoder {name} is not allowed for {} (allowed: {})",
                    container.extension(),
                    allowed.join(", ")
                )));
            }
            // The explicit encoder must belong to the requested codec: an
            // HEVC request with an H.264 encoder (or the reverse) is a
            // mistake, not a silent fallback.
            let matches_codec = container.is_webm()
                || (rate.codec == ExportCodec::Hevc) == (name == "hevc_videotoolbox");
            if !matches_codec {
                return Err(RenderError::Export(format!(
                    "encoder {name} does not match the requested codec {:?} (HEVC uses hevc_videotoolbox; H.264 uses h264_videotoolbox or libopenh264)",
                    rate.codec
                )));
            }
            if !choose(name) {
                return Err(RenderError::Export(encoder_unavailable(ffmpeg, name)));
            }
            name.to_string()
        }
        None => order
            .iter()
            .copied()
            .find(|name| choose(name))
            .ok_or_else(|| {
                if rate.codec == ExportCodec::Hevc && !container.is_webm() {
                    RenderError::Export(encoder_unavailable(ffmpeg, "hevc_videotoolbox"))
                } else {
                    RenderError::Export(format!(
                        "{} has none of {} for {} (GPL encoders are not used)",
                        ffmpeg.display(),
                        order.join(", "),
                        container.extension()
                    ))
                }
            })?
            .to_string(),
    };
    let args = encoder_args_for(&encoder, container, &encode_rate)?;
    Ok((encoder, args))
}

fn audio_encoder_args(name: &str, quality: ExportQuality) -> Vec<String> {
    let bitrate = match name {
        // The original's AVAudioEncoderBitRateKey: 256 kbit/s High, 160 Web.
        "aac" => {
            return vec![
                "-c:a".into(),
                name.to_string(),
                "-b:a".into(),
                format!("{}k", editroom_export::aac_bitrate_kbps(quality)),
            ];
        }
        "libopus" | "opus" => "128k",
        "libvorbis" | "vorbis" => "160k",
        _ => return Vec::new(),
    };
    vec![
        "-c:a".into(),
        name.to_string(),
        "-b:a".into(),
        bitrate.into(),
    ]
}

fn audio_encoder_args_for(
    name: &str,
    container: Container,
    quality: ExportQuality,
) -> Result<Vec<String>> {
    let allowed = if container.is_webm() {
        ["libopus", "opus", "libvorbis", "vorbis"].as_slice()
    } else {
        ["aac"].as_slice()
    };
    if !allowed.contains(&name) {
        return Err(RenderError::Export(format!(
            "audio encoder {name} is not allowed for {} (allowed: {})",
            container.extension(),
            allowed.join(", ")
        )));
    }
    Ok(audio_encoder_args(name, quality))
}

/// Picks an audio encoder for a container: the explicit `preferred` name when
/// given, else `aac` for mp4/mov/mkv and `libopus` → `opus` → `libvorbis` →
/// `vorbis` for webm.
pub fn select_audio_encoder(
    ffmpeg: &Path,
    container: Container,
    preferred: Option<&str>,
    quality: ExportQuality,
) -> Result<(String, Vec<String>)> {
    let available = available_audio_encoders(ffmpeg)?;
    let choose = |name: &str| available.iter().any(|e| e == name);
    let order: &[&str] = if container.is_webm() {
        &["libopus", "opus", "libvorbis", "vorbis"]
    } else {
        &["aac"]
    };
    let encoder = match preferred {
        Some(name) => {
            if !choose(name) {
                return Err(RenderError::Export(format!(
                    "requested audio encoder {name} is not available in {}",
                    ffmpeg.display()
                )));
            }
            name.to_string()
        }
        None => order
            .iter()
            .copied()
            .find(|name| choose(name))
            .ok_or_else(|| {
                RenderError::Export(format!(
                    "{} has none of {} for {} audio",
                    ffmpeg.display(),
                    order.join(", "),
                    container.extension()
                ))
            })?
            .to_string(),
    };
    let args = audio_encoder_args_for(&encoder, container, quality)?;
    Ok((encoder, args))
}

fn fps_arg(fps: f64) -> String {
    // Keep fps exact for the common integer and NTSC (30000/1001, 24000/1001) rates.
    let candidates = [
        (24.0, "24"),
        (25.0, "25"),
        (30.0, "30"),
        (50.0, "50"),
        (60.0, "60"),
    ];
    for (value, text) in candidates {
        if (fps - value).abs() < 1e-6 {
            return text.to_string();
        }
    }
    if (fps - 30000.0 / 1001.0).abs() < 0.02 {
        return "30000/1001".to_string();
    }
    if (fps - 24000.0 / 1001.0).abs() < 0.02 {
        return "24000/1001".to_string();
    }
    format!("{fps:.6}")
}

/// Temporary file guard: removes the file on drop unless disarmed.
struct TempGuard {
    path: Option<PathBuf>,
}

impl TempGuard {
    fn new(path: PathBuf) -> TempGuard {
        TempGuard { path: Some(path) }
    }
    fn disarm(&mut self) -> PathBuf {
        self.path.take().expect("guard disarmed twice")
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Child guard: kills and reaps the ffmpeg child if it is still running
/// when dropped (error paths, early returns, or a panic in the progress
/// callback).
struct ChildGuard {
    child: Option<Child>,
}

impl ChildGuard {
    fn new(child: Child) -> ChildGuard {
        ChildGuard { child: Some(child) }
    }

    fn child_mut(&mut self) -> &mut Child {
        self.child.as_mut().expect("child present until disarmed")
    }

    fn kill_and_reap(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn disarm(&mut self) -> Child {
        self.child.take().expect("child present until disarmed")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

fn temp_output_path(output: &Path, container: Container) -> PathBuf {
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let name = output
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out".to_string());
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    // Ends with the container extension so ffmpeg picks the right muxer.
    parent.join(format!(
        ".{name}.{}.{}.tmp.{}",
        std::process::id(),
        counter,
        container.extension()
    ))
}

fn absolute(path: &Path) -> Option<PathBuf> {
    std::path::absolute(path).ok()
}

/// Composes and exports `spec` to `output`.
///
/// `on_progress` runs on the calling thread after each frame is written.
/// When `cancel` becomes true the export stops, the child is killed and the
/// temporary output removed, returning [`RenderError::Cancelled`].
/// Preconditions checked before spawning ffmpeg:
/// - the spec validates (finite times, output size within 16384 px / 64 MP);
/// - the timeline is not empty (`total_frames > 0`);
/// - `output` is not an input media file, a protected path, or an existing
///   file when `options.overwrite` is false.
pub fn export_composed(
    spec: &RenderSpec,
    provider: &mut dyn FrameProvider,
    output: &Path,
    options: &ExportOptions,
    on_progress: &mut dyn FnMut(ExportProgress),
    cancel: &AtomicBool,
) -> Result<ExportReport> {
    export_composed_with(
        spec,
        provider,
        output,
        options,
        RateControl::default(),
        on_progress,
        cancel,
    )
}

/// [`export_composed`] with an explicit codec and quality tier (the export
/// sheet's `codec` and `quality`; see [`RateControl`]).
pub fn export_composed_with(
    spec: &RenderSpec,
    provider: &mut dyn FrameProvider,
    output: &Path,
    options: &ExportOptions,
    rate: RateControl,
    on_progress: &mut dyn FnMut(ExportProgress),
    cancel: &AtomicBool,
) -> Result<ExportReport> {
    if cancel.load(Ordering::SeqCst) {
        return Err(RenderError::Cancelled);
    }
    validate_render_spec(spec)?;
    let (range_start, total_frames) = match options.range {
        None => {
            let total = spec.total_frames();
            if total == 0 {
                return Err(RenderError::InvalidSpec(
                    "timeline is empty (duration <= 0); nothing to export".into(),
                ));
            }
            (0.0, total)
        }
        Some((start, end)) => {
            if !start.is_finite() || !end.is_finite() || start < 0.0 {
                return Err(RenderError::InvalidSpec(format!(
                    "export range {start}..{end} is not a finite non-negative range"
                )));
            }
            if end <= start {
                return Err(RenderError::InvalidSpec(
                    "export range is empty (end <= start); nothing to export".into(),
                ));
            }
            let frames = ((end - start) * spec.fps).round();
            if !frames.is_finite() || frames < 1.0 {
                return Err(RenderError::InvalidSpec(
                    "export range is shorter than one frame".into(),
                ));
            }
            (start, frames as u64)
        }
    };
    // Reframing is part of the composition: the compositor lays layers out
    // on the aspect-preserving cover canvas and crops the output window
    // (the original `CompositionBuilder.build` reframe branch), so there is
    // no post-compose resample. An explicit `options.reframe` overrides a
    // reframe already on the spec.
    let effective_reframe = options.reframe.or(spec.reframe);
    let (out_width, out_height) = match &effective_reframe {
        Some(rf) => {
            if !rf.center_x.is_finite() || !rf.center_y.is_finite() {
                return Err(RenderError::InvalidSpec(format!(
                    "reframe centre ({}, {}) is not finite",
                    rf.center_x, rf.center_y
                )));
            }
            if crate::frame::checked_bgra_len(rf.width, rf.height).is_none() {
                return Err(RenderError::InvalidSpec(format!(
                    "reframe output size {}x{} exceeds the frame limits",
                    rf.width, rf.height
                )));
            }
            (rf.width, rf.height)
        }
        None => (spec.width, spec.height),
    };
    let ffmpeg = match &options.ffmpeg {
        Some(path) => path.clone(),
        None => editroom_export::locate_ffmpeg().ok_or_else(|| {
            RenderError::Export(
                "ffmpeg not found (looked next to this program, /opt/homebrew/bin, /usr/local/bin, /usr/bin)"
                    .into(),
            )
        })?,
    };
    if !ffmpeg.is_file() {
        return Err(RenderError::Export(format!(
            "ffmpeg not found at {}",
            ffmpeg.display()
        )));
    }
    let output_abs = absolute(output).ok_or_else(|| {
        RenderError::Export(format!("cannot resolve output path {}", output.display()))
    })?;
    let audio_abs = match &options.audio {
        Some(path) => {
            let abs = absolute(path).ok_or_else(|| {
                RenderError::Export(format!("cannot resolve audio path {}", path.display()))
            })?;
            if !abs.is_file() {
                return Err(RenderError::Export(format!(
                    "audio input {} does not exist",
                    abs.display()
                )));
            }
            Some(abs)
        }
        None => None,
    };

    // Refuse to write over any input media or protected file (project file).
    for layer in &spec.layers {
        if let LayerSource::Media { path } = &layer.source
            && !path.is_empty()
            && editroom_export::paths_same(&output_abs, Path::new(path))
        {
            return Err(RenderError::Export(format!(
                "refusing to overwrite input media {} with the export output",
                path
            )));
        }
    }
    for protected in &options.protected_paths {
        if editroom_export::paths_same(&output_abs, protected) {
            return Err(RenderError::Export(format!(
                "refusing to overwrite protected file {} with the export output",
                protected.display()
            )));
        }
    }
    if let Some(audio) = &audio_abs
        && editroom_export::paths_same(&output_abs, audio)
    {
        return Err(RenderError::Export(
            "refusing to export the output over the audio input".into(),
        ));
    }
    if output_abs.exists() && !options.overwrite {
        return Err(RenderError::Export(format!(
            "output {} already exists (set overwrite to replace it)",
            output_abs.display()
        )));
    }

    let mut render_spec = spec.clone();
    render_spec.reframe = effective_reframe;
    validate_render_spec(&render_spec)?;
    let mut compositor = Compositor::new(render_spec)?;
    let fps = spec.fps;
    let (encoder, enc_args) = select_encoder_for(
        &ffmpeg,
        options.container,
        options.encoder.as_deref(),
        &rate,
        out_width,
        out_height,
        fps,
    )?;
    let audio_enc = if audio_abs.is_some() {
        Some(select_audio_encoder(
            &ffmpeg,
            options.container,
            options.audio_encoder.as_deref(),
            rate.quality,
        )?)
    } else {
        None
    };
    let duration = total_frames as f64 / fps;

    let temp = temp_output_path(&output_abs, options.container);
    let mut temp_guard = TempGuard::new(temp.clone());

    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "bgra".into(),
        "-s".into(),
        format!("{out_width}x{out_height}"),
        "-r".into(),
        fps_arg(fps),
        "-i".into(),
        "-".into(),
    ];
    if let Some(audio) = &audio_abs {
        args.push("-i".into());
        args.push(audio.display().to_string());
        args.extend(["-map".into(), "0:v:0".into(), "-map".into(), "1:a:0".into()]);
    } else {
        args.push("-an".into());
    }
    args.extend(enc_args);
    if let Some((_, audio_args)) = &audio_enc {
        args.extend(audio_args.iter().cloned());
    }
    if matches!(options.container, Container::Mp4 | Container::Mov) {
        args.extend(["-movflags".into(), "+faststart".into()]);
    }
    args.push(temp.display().to_string());

    let mut command = Command::new(&ffmpeg);
    command
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let child = command
        .spawn()
        .map_err(|e| RenderError::Export(format!("spawning {}: {e}", ffmpeg.display())))?;
    let mut child_guard = ChildGuard::new(child);

    let stderr_pipe = child_guard.child_mut().stderr.take();
    let stderr_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let mut stdin = match child_guard.child_mut().stdin.take() {
        Some(stdin) => stdin,
        None => {
            drop(stderr_thread);
            return Err(RenderError::Export("ffmpeg stdin was not piped".into()));
        }
    };

    let mut written_frames = 0u64;
    for index in 0..total_frames {
        if cancel.load(Ordering::SeqCst) {
            drop(stdin);
            child_guard.kill_and_reap();
            let _ = stderr_thread.join();
            return Err(RenderError::Cancelled);
        }
        let t = range_start + frame_time(index, fps);
        let frame = match compositor.render_frame(t, provider) {
            Ok(frame) => frame,
            Err(error) => {
                drop(stdin);
                child_guard.kill_and_reap();
                let _ = stderr_thread.join();
                return Err(error);
            }
        };
        if frame.width != out_width || frame.height != out_height {
            drop(stdin);
            child_guard.kill_and_reap();
            let _ = stderr_thread.join();
            return Err(RenderError::Export(format!(
                "compositor returned {}x{} for a {out_width}x{out_height} export",
                frame.width, frame.height
            )));
        }
        if let Err(error) = stdin.write_all(&frame.data) {
            drop(stdin);
            child_guard.kill_and_reap();
            let stderr = stderr_thread.join().unwrap_or_default();
            let message = String::from_utf8_lossy(&stderr).trim_end().to_string();
            return Err(RenderError::Export(format!(
                "writing frame {index} to ffmpeg failed ({error}); ffmpeg said: {message}"
            )));
        }
        written_frames = index + 1;
        on_progress(ExportProgress {
            frame: written_frames,
            total_frames,
            time: written_frames as f64 / fps,
        });
    }
    drop(stdin);
    let mut child = child_guard.disarm();
    let status = child
        .wait()
        .map_err(|e| RenderError::Export(format!("waiting for ffmpeg: {e}")))?;
    let stderr = stderr_thread.join().unwrap_or_default();
    if !status.success() {
        let message = String::from_utf8_lossy(&stderr).trim_end().to_string();
        return Err(RenderError::Export(format!(
            "ffmpeg exited with {status}: {message}"
        )));
    }
    let temp_path = temp_guard.disarm();
    std::fs::rename(&temp_path, &output_abs).map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        RenderError::Io(e)
    })?;
    let bytes = std::fs::metadata(&output_abs).map(|m| m.len()).unwrap_or(0);
    Ok(ExportReport {
        output: output_abs,
        frames: written_frames,
        duration,
        fps,
        width: out_width,
        height: out_height,
        encoder,
        bytes,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        command: args,
    })
}

/// Composes one frame at `t` and compares it to an exported file's frame at
/// the same time: used by the evidence test that the export path is
/// pixel-consistent with direct composition. Returns the mean absolute
/// per-channel difference (0...255).
pub fn compare_exported_frame(
    ffmpeg: &Path,
    exported: &Path,
    width: u32,
    height: u32,
    t: f64,
    direct: &Frame,
) -> Result<f64> {
    let output = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-ss",
            &format!("{t:.6}"),
        ])
        .arg("-i")
        .arg(exported)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "bgra", "-"])
        .output()
        .map_err(|e| RenderError::Export(format!("running {}: {e}", ffmpeg.display())))?;
    if !output.status.success() {
        return Err(RenderError::Export(format!(
            "ffmpeg frame extraction failed: {}",
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }
    let expected = width as usize * height as usize * 4;
    if output.stdout.len() < expected {
        return Err(RenderError::Export(format!(
            "extracted frame has {} bytes, expected {expected}",
            output.stdout.len()
        )));
    }
    let exported_frame = Frame::from_bgra(width, height, output.stdout[..expected].to_vec())
        .ok_or_else(|| RenderError::Export("extracted frame size mismatch".into()))?;
    Ok(mean_abs_diff(direct, &exported_frame))
}

/// Convenience for the evidence pipeline: a full-frame diff summary between
/// two frames.
pub fn frame_diff(a: &Frame, b: &Frame) -> f64 {
    mean_abs_diff(a, b)
}

/// Used by tests: the container's default extension.
pub fn container_extension(container: Container) -> &'static str {
    container.extension()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::NoFrames;
    use crate::frame::Rgba;
    use crate::spec::RenderLayer;

    fn require_ffmpeg() -> PathBuf {
        editroom_export::locate_ffmpeg()
            .expect("ffmpeg not found: export tests require ffmpeg on the gate machine")
    }

    fn options_for(ffmpeg: &Path) -> ExportOptions {
        ExportOptions {
            ffmpeg: Some(ffmpeg.to_path_buf()),
            ..ExportOptions::default()
        }
    }

    fn tiny_spec() -> RenderSpec {
        let mut spec = RenderSpec::new(64, 48, 10.0);
        spec.duration = 0.5;
        let mut layer = RenderLayer::solid("s", Rgba::new(1.0, 0.2, 0.1, 1.0), 0.0, 0.5);
        layer.transform.opacity = 1.0;
        spec.layers.push(layer);
        spec
    }

    fn extract_frame(ffmpeg: &Path, path: &Path, width: u32, height: u32, t: f64) -> Frame {
        let output = Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-ss",
                &format!("{t:.6}"),
            ])
            .arg("-i")
            .arg(path)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "bgra", "-"])
            .output()
            .expect("ffmpeg extract");
        assert!(output.status.success(), "extract failed");
        let expected = width as usize * height as usize * 4;
        assert!(output.stdout.len() >= expected, "extracted frame too small");
        Frame::from_bgra(width, height, output.stdout[..expected].to_vec()).expect("frame")
    }

    /// Decodes every frame of `path` (BGRA rawvideo from ffmpeg) for
    /// content assertions on a small exported fixture.
    fn decode_all_frames(ffmpeg: &Path, path: &Path, width: u32, height: u32) -> Vec<Frame> {
        let output = Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "bgra", "-"])
            .output()
            .expect("decode export");
        assert!(
            output.status.success(),
            "decoding {} failed: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        let frame_bytes = width as usize * height as usize * 4;
        assert!(output.stdout.len() >= frame_bytes, "no frame decoded");
        output
            .stdout
            .chunks_exact(frame_bytes)
            .map(|chunk| Frame::from_bgra(width, height, chunk.to_vec()).expect("frame"))
            .collect()
    }

    /// Mean R, G, B in 0..=1 over a frame.
    fn frame_mean_rgb(frame: &Frame) -> (f64, f64, f64) {
        let (mut r, mut g, mut b) = (0.0f64, 0.0f64, 0.0f64);
        for y in 0..frame.height {
            for x in 0..frame.width {
                let pixel = frame.get(x, y);
                r += f64::from(pixel.r);
                g += f64::from(pixel.g);
                b += f64::from(pixel.b);
            }
        }
        let n = f64::from(frame.width.max(1) * frame.height.max(1));
        (r / n, g / n, b / n)
    }

    fn bright_pixels(frame: &Frame) -> usize {
        let mut count = 0;
        for y in 0..frame.height {
            for x in 0..frame.width {
                let p = frame.get(x, y);
                if p.r > 0.5 && p.g > 0.5 && p.b > 0.5 {
                    count += 1;
                }
            }
        }
        count
    }

    #[test]
    fn export_draws_captions_and_no_caption_export_stays_plain() {
        use crate::captions::CaptionOverlay;
        use editroom_project::captions::{CaptionBlock, CaptionStyle, CaptionWord};
        let ffmpeg = require_ffmpeg();
        let dir = std::env::temp_dir().join(format!(
            "editroom-render-caption-export-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let captioned_out = dir.join("captioned.mp4");
        let plain_out = dir.join("plain.mp4");

        let mut spec = RenderSpec::new(160, 90, 10.0);
        spec.duration = 0.3;
        spec.background = Rgba::BLACK;
        let block = CaptionBlock {
            clip_id: editroom_project::ClipId::new_v4(),
            asset_id: editroom_project::AssetId::new_v4(),
            start: 0.0,
            end: 0.3,
            words: vec![CaptionWord {
                start: 0.0,
                end: 0.3,
                text: "Hi".into(),
                source: 0.0,
                covers: vec![0.0],
            }],
        };
        let style = CaptionStyle {
            size: 80.0,
            outline: false,
            highlight: false,
            ..CaptionStyle::default()
        };
        spec.captions = Some(CaptionOverlay {
            style,
            blocks: vec![block],
        });
        let options = options_for(&ffmpeg);
        let cancel = AtomicBool::new(false);
        let report = export_composed(
            &spec,
            &mut NoFrames,
            &captioned_out,
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect("captioned export");
        assert_eq!(report.frames, 3);
        let exported = extract_frame(&ffmpeg, &captioned_out, 160, 90, 0.0);
        assert!(
            bright_pixels(&exported) > 20,
            "exported caption pixels: {}",
            bright_pixels(&exported)
        );

        // The same spec without captions exports the plain black frame.
        let mut plain_spec = spec.clone();
        plain_spec.captions = None;
        export_composed(
            &plain_spec,
            &mut NoFrames,
            &plain_out,
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect("plain export");
        let plain = extract_frame(&ffmpeg, &plain_out, 160, 90, 0.0);
        assert_eq!(
            bright_pixels(&plain),
            0,
            "a spec without captions exports the unchanged picture"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn frame_time_samples_inside_each_output_frame() {
        assert!((frame_time(0, 30.0) - 1e-4).abs() < 1e-12);
        assert!((frame_time(30, 30.0) - 1.0001).abs() < 1e-9);
    }

    fn test_rate(
        codec: ExportCodec,
        quality: ExportQuality,
        width: u32,
        height: u32,
        fps: f64,
    ) -> EncoderRate {
        EncoderRate {
            control: RateControl { codec, quality },
            width,
            height,
            fps,
        }
    }

    #[test]
    fn only_allowed_encoders_are_accepted_per_container() {
        let rate = test_rate(ExportCodec::H264, ExportQuality::High, 1280, 720, 30.0);
        // GPL encoders are refused outright, even when explicitly named.
        assert!(encoder_args_for("libx264", Container::Mp4, &rate).is_err());
        assert!(encoder_args_for("libx265", Container::Mp4, &rate).is_err());
        assert!(encoder_args_for("x265", Container::Mp4, &rate).is_err());
        assert!(encoder_args_for("h264_videotoolbox", Container::Mp4, &rate).is_ok());
        assert!(encoder_args_for("libopenh264", Container::Mkv, &rate).is_ok());
        assert!(encoder_args_for("h264_videotoolbox", Container::Webm, &rate).is_err());
        assert!(encoder_args_for("libvpx-vp9", Container::Webm, &rate).is_ok());
        assert!(encoder_args_for("libvpx", Container::Webm, &rate).is_ok());
        // HEVC is allowed in the mp4/mov/mkv containers and never in webm.
        assert!(encoder_args_for("hevc_videotoolbox", Container::Mp4, &rate).is_ok());
        assert!(encoder_args_for("hevc_videotoolbox", Container::Mov, &rate).is_ok());
        assert!(encoder_args_for("hevc_videotoolbox", Container::Mkv, &rate).is_ok());
        assert!(encoder_args_for("hevc_videotoolbox", Container::Webm, &rate).is_err());
        assert!(audio_encoder_args_for("aac", Container::Mp4, ExportQuality::High).is_ok());
        assert!(audio_encoder_args_for("aac", Container::Webm, ExportQuality::High).is_err());
        assert!(audio_encoder_args_for("libopus", Container::Webm, ExportQuality::High).is_ok());
        assert!(audio_encoder_args_for("libopus", Container::Mov, ExportQuality::High).is_err());
        assert_eq!(Container::Mkv.extension(), "mkv");
        assert_eq!(Container::Webm.extension(), "webm");
        assert!(Container::Webm.is_webm());
        assert!(!Container::Mp4.is_webm());
    }

    #[test]
    fn quality_tier_maps_to_each_encoders_rate_control() {
        let arg = |args: &[String], flag: &str| -> Option<String> {
            args.iter()
                .position(|a| a == flag)
                .and_then(|i| args.get(i + 1).cloned())
        };
        // VideoToolbox: constant quality, 65 for High on both codecs, the
        // calibrated Web values, the 2-second keyframe interval (30 fps ->
        // 60), and the hvc1 tag for HEVC in mp4/mov only.
        let h264_high = video_encoder_args(
            "h264_videotoolbox",
            Container::Mp4,
            &test_rate(ExportCodec::H264, ExportQuality::High, 1280, 720, 30.0),
        );
        assert_eq!(arg(&h264_high, "-q:v").as_deref(), Some("65"));
        assert_eq!(arg(&h264_high, "-g").as_deref(), Some("60"));
        assert!(arg(&h264_high, "-tag:v").is_none());
        let h264_web = video_encoder_args(
            "h264_videotoolbox",
            Container::Mp4,
            &test_rate(ExportCodec::H264, ExportQuality::Web, 1280, 720, 30.0),
        );
        assert_eq!(arg(&h264_web, "-q:v").as_deref(), Some("45"));
        let hevc_high = video_encoder_args(
            "hevc_videotoolbox",
            Container::Mp4,
            &test_rate(ExportCodec::Hevc, ExportQuality::High, 1280, 720, 30.0),
        );
        assert_eq!(arg(&hevc_high, "-q:v").as_deref(), Some("65"));
        assert_eq!(arg(&hevc_high, "-tag:v").as_deref(), Some("hvc1"));
        assert_eq!(arg(&hevc_high, "-pix_fmt").as_deref(), Some("yuv420p"));
        let hevc_web = video_encoder_args(
            "hevc_videotoolbox",
            Container::Mkv,
            &test_rate(ExportCodec::Hevc, ExportQuality::Web, 1280, 720, 30.0),
        );
        assert_eq!(arg(&hevc_web, "-q:v").as_deref(), Some("50"));
        assert!(
            arg(&hevc_web, "-tag:v").is_none(),
            "mkv takes no hvc1 sample entry tag"
        );
        // libopenh264: the original's bitrate budget (0.2 / 0.085 bpp) as
        // the average, a maxrate cap at the same value and a 2 s buffer.
        let oh264_high = video_encoder_args(
            "libopenh264",
            Container::Mp4,
            &test_rate(ExportCodec::H264, ExportQuality::High, 1280, 720, 30.0),
        );
        // 1280 * 720 * 30 * 0.2 = 5_529_600 bit/s -> 5529k.
        assert_eq!(arg(&oh264_high, "-b:v").as_deref(), Some("5529k"));
        assert_eq!(arg(&oh264_high, "-maxrate").as_deref(), Some("5529k"));
        assert_eq!(arg(&oh264_high, "-bufsize").as_deref(), Some("11058k"));
        assert_eq!(arg(&oh264_high, "-g").as_deref(), Some("60"));
        let oh264_web = video_encoder_args(
            "libopenh264",
            Container::Mp4,
            &test_rate(ExportCodec::H264, ExportQuality::Web, 1280, 720, 30.0),
        );
        // 1280 * 720 * 30 * 0.085 = 2_350_080 bit/s -> 2350k (42.5 %).
        assert_eq!(arg(&oh264_web, "-b:v").as_deref(), Some("2350k"));
        // Tiny outputs keep the 200 kbit/s floor; the budget counts at most
        // 60 fps (fps.min(60) like the original), the keyframe interval
        // still follows the real frame rate (120 fps -> 240 frames).
        let tiny = video_encoder_args(
            "libopenh264",
            Container::Mp4,
            &test_rate(ExportCodec::H264, ExportQuality::Web, 64, 36, 120.0),
        );
        assert_eq!(arg(&tiny, "-b:v").as_deref(), Some("200k"));
        assert_eq!(arg(&tiny, "-g").as_deref(), Some("240"));
        let capped = video_encoder_args(
            "libopenh264",
            Container::Mp4,
            &test_rate(ExportCodec::H264, ExportQuality::High, 1280, 720, 120.0),
        );
        assert_eq!(arg(&capped, "-b:v").as_deref(), Some("11059k"));
        // Audio: the original's AAC bitrates by tier.
        assert_eq!(
            audio_encoder_args("aac", ExportQuality::High),
            vec!["-c:a", "aac", "-b:a", "256k"]
        );
        assert_eq!(
            audio_encoder_args("aac", ExportQuality::Web),
            vec!["-c:a", "aac", "-b:a", "160k"]
        );
        // The default rate control is the original's default export: H.264, High.
        assert_eq!(
            RateControl::default(),
            RateControl::new(ExportCodec::H264, ExportQuality::High)
        );
    }

    #[test]
    fn encoder_selection_prefers_videotoolbox_and_honours_explicit_choice() {
        let ffmpeg = require_ffmpeg();
        let available = available_encoders(&ffmpeg).expect("encoders");
        let rate = RateControl::default();
        let (name, args) =
            select_encoder_for(&ffmpeg, Container::Mp4, None, &rate, 1280, 720, 30.0)
                .expect("auto encoder");
        let expected = ["h264_videotoolbox", "libopenh264"]
            .into_iter()
            .find(|n| available.iter().any(|a| a == n))
            .expect("one h264 encoder");
        assert_eq!(name, expected);
        assert!(args.contains(&"-pix_fmt".to_string()));
        if available.iter().any(|a| a == "h264_videotoolbox") {
            let (explicit, _) = select_encoder_for(
                &ffmpeg,
                Container::Mp4,
                Some("h264_videotoolbox"),
                &rate,
                1280,
                720,
                30.0,
            )
            .expect("explicit");
            assert_eq!(explicit, "h264_videotoolbox");
        }
        assert!(
            select_encoder_for(
                &ffmpeg,
                Container::Mp4,
                Some("not_a_real_encoder"),
                &rate,
                1280,
                720,
                30.0
            )
            .is_err()
        );
        // The GPL x264/x265 encoders are refused even when asked for by name.
        assert!(
            select_encoder_for(
                &ffmpeg,
                Container::Mp4,
                Some("libx265"),
                &rate,
                1280,
                720,
                30.0
            )
            .is_err()
        );
        // HEVC: VideoToolbox when the ffmpeg has it, an honest error saying
        // why when it does not (never a GPL fallback).
        let hevc_rate = RateControl::new(ExportCodec::Hevc, ExportQuality::High);
        match select_encoder_for(&ffmpeg, Container::Mp4, None, &hevc_rate, 1280, 720, 30.0) {
            Ok((encoder, args)) => {
                assert_eq!(encoder, "hevc_videotoolbox");
                let at = args.iter().position(|a| a == "-q:v").expect("-q:v");
                assert_eq!(args[at + 1], "65");
            }
            Err(error) => {
                let text = error.to_string();
                assert!(
                    available.iter().all(|a| a != "hevc_videotoolbox"),
                    "selection only fails when the encoder is missing: {text}"
                );
                assert!(
                    text.contains("HEVC export is not available")
                        && text.contains("hevc_videotoolbox")
                        && text.contains("never linked"),
                    "the error explains why: {text}"
                );
            }
        }
    }

    #[test]
    fn webm_refuses_hevc_and_mismatched_explicit_encoders_are_refused() {
        let ffmpeg = require_ffmpeg();
        let hevc_rate = RateControl::new(ExportCodec::Hevc, ExportQuality::High);
        // WebM carries VP9/VP8 only: HEVC on WebM is refused up front, as
        // the planner refuses it.
        let error = select_encoder_for(&ffmpeg, Container::Webm, None, &hevc_rate, 1280, 720, 30.0)
            .expect_err("HEVC is not a WebM codec");
        assert!(
            error
                .to_string()
                .contains("HEVC export is not available for webm"),
            "{error}"
        );
        // An explicit encoder must belong to the requested codec: an HEVC
        // request with an H.264 encoder (or the reverse) is an error, not a
        // silent fallback.
        let h264_rate = RateControl::default();
        let error = select_encoder_for(
            &ffmpeg,
            Container::Mp4,
            Some("hevc_videotoolbox"),
            &h264_rate,
            1280,
            720,
            30.0,
        )
        .expect_err("HEVC encoder for an H.264 request");
        assert!(
            error
                .to_string()
                .contains("does not match the requested codec"),
            "{error}"
        );
        let error = select_encoder_for(
            &ffmpeg,
            Container::Mp4,
            Some("h264_videotoolbox"),
            &hevc_rate,
            1280,
            720,
            30.0,
        )
        .expect_err("H.264 encoder for an HEVC request");
        assert!(
            error
                .to_string()
                .contains("does not match the requested codec"),
            "{error}"
        );
        let available = available_encoders(&ffmpeg).expect("encoders");
        if available.iter().any(|e| e == "hevc_videotoolbox") {
            let (name, _) = select_encoder_for(
                &ffmpeg,
                Container::Mp4,
                Some("hevc_videotoolbox"),
                &hevc_rate,
                1280,
                720,
                30.0,
            )
            .expect("the matching explicit encoder is accepted");
            assert_eq!(name, "hevc_videotoolbox");
        }
        assert!(
            select_encoder_for(
                &ffmpeg,
                Container::Webm,
                Some("h264_videotoolbox"),
                &h264_rate,
                1280,
                720,
                30.0
            )
            .is_err()
        );
        // Writes the tier-mapped VP9 arguments (CRF by tier, -g, -row-mt).
        let web_rate = RateControl::new(ExportCodec::H264, ExportQuality::Web);
        if let Ok((name, args)) =
            select_encoder_for(&ffmpeg, Container::Webm, None, &web_rate, 1280, 720, 30.0)
        {
            assert!(name.starts_with("libvpx"), "{name}");
            assert!(args.windows(2).any(|p| p == ["-g", "60"]), "{args:?}");
            if name == "libvpx-vp9" {
                assert!(args.windows(2).any(|p| p == ["-row-mt", "1"]), "{args:?}");
                assert!(args.windows(2).any(|p| p == ["-crf", "40"]), "{args:?}");
            }
        }
    }

    #[test]
    fn hevc_export_writes_an_hvc1_hevc_mp4_consistent_with_h264() {
        let ffmpeg = require_ffmpeg();
        let available = available_encoders(&ffmpeg).expect("encoders");
        if !available.iter().any(|a| a == "hevc_videotoolbox") {
            eprintln!("skipping: this ffmpeg has no hevc_videotoolbox encoder");
            return;
        }
        let dir = std::env::temp_dir().join(format!("editroom-render-hevc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let spec = tiny_spec();
        let cancel = AtomicBool::new(false);
        let mut options = options_for(&ffmpeg);
        options.overwrite = true;

        let h264_out = dir.join("h264.mp4");
        let h264 = export_composed_with(
            &spec,
            &mut NoFrames,
            &h264_out,
            &options,
            RateControl::new(ExportCodec::H264, ExportQuality::High),
            &mut |_| {},
            &cancel,
        )
        .expect("h264 export");
        let hevc_out = dir.join("hevc.mp4");
        let hevc = export_composed_with(
            &spec,
            &mut NoFrames,
            &hevc_out,
            &options,
            RateControl::new(ExportCodec::Hevc, ExportQuality::Web),
            &mut |_| {},
            &cancel,
        )
        .expect("hevc export");
        assert_eq!(h264.encoder, "h264_videotoolbox");
        assert_eq!(hevc.encoder, "hevc_videotoolbox");
        assert_eq!(hevc.frames, h264.frames);
        assert!(hevc.bytes > 100);

        let probe = editroom_export::ffprobe(&hevc_out, &ffmpeg).expect("probe hevc");
        let video = &probe.streams[0];
        assert_eq!(video.kind, "video");
        assert_eq!(video.codec, "hevc");
        assert_eq!((video.width, video.height), (Some(64), Some(48)));
        // The mp4 sample entry is hvc1 (what QuickTime/Safari play).
        let tag = Command::new(&ffmpeg)
            .args(["-hide_banner", "-i"])
            .arg(&hevc_out)
            .output()
            .expect("ffmpeg -i");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&tag.stdout),
            String::from_utf8_lossy(&tag.stderr)
        );
        assert!(
            text.contains("hvc1") || text.contains("Video: hevc"),
            "ffmpeg reads the HEVC stream: {text}"
        );
        let tag_probe = Command::new(ffmpeg.with_file_name("ffprobe"))
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_tag_string",
                "-of",
                "csv=p=0",
            ])
            .arg(&hevc_out)
            .output();
        if let Ok(output) = tag_probe
            && output.status.success()
        {
            let tag = String::from_utf8_lossy(&output.stdout).trim().to_string();
            assert_eq!(tag, "hvc1", "mp4 sample entry tag");
        }

        // Pixel consistency with the H.264 export: both are decoded back
        // with ffmpeg and compared to the directly composed frame.
        let mut compositor = Compositor::new(spec.clone()).expect("compositor");
        let direct = compositor
            .render_frame(0.0, &mut NoFrames)
            .expect("direct frame");
        let diff_h264 =
            compare_exported_frame(&ffmpeg, &h264_out, 64, 48, 0.0, &direct).expect("h264 frame");
        let diff_hevc =
            compare_exported_frame(&ffmpeg, &hevc_out, 64, 48, 0.0, &direct).expect("hevc frame");
        assert!(
            diff_hevc < 12.0 && diff_h264 < 12.0,
            "exported frame mean abs diff: h264 {diff_h264:.2}, hevc {diff_hevc:.2}"
        );
        assert!(
            (diff_hevc - diff_h264).abs() < 6.0,
            "hevc and h264 exports differ from each other: {diff_hevc:.2} vs {diff_h264:.2}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn encoder_query_times_out_and_reaps_the_child() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "editroom-render-enc-timeout-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let script = dir.join("slow-ffmpeg");
        // Atomic write + chmod + rename: no exec of a half-written script
        // (ETXTBSY on virtiofs).
        {
            use std::io::Write as _;
            let temp = dir.join(format!(".slow-ffmpeg.tmp-{}", std::process::id()));
            {
                let mut file = std::fs::File::create(&temp).expect("write script temp");
                file.write_all(b"#!/bin/sh\nexec sleep 30\n")
                    .expect("write script");
            }
            let mut permissions = std::fs::metadata(&temp)
                .expect("script metadata")
                .permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(&temp, permissions).expect("chmod");
            std::fs::rename(&temp, &script).expect("script rename");
        }
        let started = Instant::now();
        let err =
            query_encoders(&script, Duration::from_millis(200), 'V').expect_err("must time out");
        assert!(err.to_string().contains("timed out"), "{err}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout was bounded"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_writes_a_playable_mp4_atomically_with_progress_and_cancellation() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-render-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let out = dir.join("out.mp4");
        let _ = std::fs::remove_file(&out);

        let spec = tiny_spec();
        let options = options_for(&ffmpeg);
        let cancel = AtomicBool::new(false);
        let mut progress = Vec::new();
        let report = export_composed(
            &spec,
            &mut NoFrames,
            &out,
            &options,
            &mut |p| progress.push(p),
            &cancel,
        )
        .expect("export succeeds");
        assert_eq!(report.frames, 5);
        assert!((report.duration - 0.5).abs() < 1e-9);
        assert_eq!((report.width, report.height), (64, 48));
        assert!(out.is_file());
        assert!(report.bytes > 100);
        assert_eq!(progress.len(), 5);
        assert_eq!(progress.last().unwrap().frame, 5);
        // No temp file left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "temp files: {leftovers:?}");

        // ffprobe reads it back as h264 at 64x48 with 5 frames.
        let probe = editroom_export::ffprobe(&out, &ffmpeg).expect("ffprobe export");
        let video = &probe.streams[0];
        assert_eq!(video.kind, "video");
        assert_eq!(video.codec, "h264");
        assert_eq!((video.width, video.height), (Some(64), Some(48)));
        assert!(
            probe.duration >= 0.45 && probe.duration <= 0.6,
            "duration {}",
            probe.duration
        );

        // Cancellation before starting writes nothing.
        let cancelled_out = dir.join("cancelled.mp4");
        let cancel = AtomicBool::new(true);
        let err = export_composed(
            &spec,
            &mut NoFrames,
            &cancelled_out,
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect_err("cancelled");
        assert!(matches!(err, RenderError::Cancelled));
        assert!(!cancelled_out.exists());

        // Cancellation mid-run leaves no destination and no temp file.
        let cancel = AtomicBool::new(false);
        let mut count = 0;
        let err = export_composed(
            &spec,
            &mut NoFrames,
            &cancelled_out,
            &options,
            &mut |_| {
                count += 1;
                cancel.store(true, Ordering::SeqCst);
            },
            &cancel,
        )
        .expect_err("cancelled mid run");
        assert!(matches!(err, RenderError::Cancelled));
        assert!(count >= 1);
        assert!(
            !cancelled_out.exists(),
            "partial output must not be visible"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files after cancel: {leftovers:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_output_is_refused_unless_overwrite_is_set() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-render-overwrite-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let out = dir.join("existing.mp4");
        std::fs::write(&out, b"sentinel bytes").expect("seed target");
        let spec = tiny_spec();
        let cancel = AtomicBool::new(false);
        let mut options = options_for(&ffmpeg);
        let err = export_composed(&spec, &mut NoFrames, &out, &options, &mut |_| {}, &cancel)
            .expect_err("must refuse existing target");
        assert!(err.to_string().contains("already exists"), "{err}");
        assert_eq!(std::fs::read(&out).expect("still there"), b"sentinel bytes");
        // With overwrite the destination is replaced by a real mp4.
        options.overwrite = true;
        let report = export_composed(&spec, &mut NoFrames, &out, &options, &mut |_| {}, &cancel)
            .expect("overwrite succeeds");
        assert_eq!(report.frames, 5);
        assert_ne!(std::fs::read(&out).expect("replaced"), b"sentinel bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_may_not_equal_input_media_or_protected_paths() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-render-protect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let source = dir.join("clip.mp4");
        std::fs::write(&source, b"source").expect("seed source");
        let mut spec = RenderSpec::new(64, 48, 10.0);
        spec.duration = 0.2;
        spec.layers.push(RenderLayer::media(
            "m",
            source.to_string_lossy().into_owned(),
            0.0,
            0.2,
        ));
        let cancel = AtomicBool::new(false);
        let mut options = options_for(&ffmpeg);
        options.overwrite = true;
        let err = export_composed(
            &spec,
            &mut NoFrames,
            &source,
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect_err("output == input media must be refused");
        assert!(err.to_string().contains("input media"), "{err}");
        assert_eq!(std::fs::read(&source).expect("source intact"), b"source");

        // A protected path (e.g. the project file) is refused too.
        let project = dir.join("show.room");
        std::fs::write(&project, b"project").expect("seed project");
        options.protected_paths = vec![project.clone()];
        let err = export_composed(
            &tiny_spec(),
            &mut NoFrames,
            &project,
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect_err("protected path must be refused");
        assert!(err.to_string().contains("protected file"), "{err}");
        assert_eq!(std::fs::read(&project).expect("project intact"), b"project");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_timeline_is_refused_instead_of_exporting_one_frame() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-render-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let spec = RenderSpec::new(64, 48, 30.0);
        assert_eq!(spec.total_frames(), 0, "empty timeline has zero frames");
        let out = dir.join("empty.mp4");
        let cancel = AtomicBool::new(false);
        let err = export_composed(
            &spec,
            &mut NoFrames,
            &out,
            &options_for(&ffmpeg),
            &mut |_| {},
            &cancel,
        )
        .expect_err("empty timeline must be rejected");
        assert!(matches!(err, RenderError::InvalidSpec(_)), "{err}");
        assert!(!out.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_panic_still_kills_and_reaps_and_cleans_temp_files() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-render-panic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let out = dir.join("panic.mp4");
        let spec = tiny_spec();
        let cancel = AtomicBool::new(false);
        let options = options_for(&ffmpeg);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            export_composed(
                &spec,
                &mut NoFrames,
                &out,
                &options,
                &mut |_| {
                    panic!("progress callback exploded");
                },
                &cancel,
            )
        }));
        assert!(result.is_err(), "panic should propagate");
        assert!(!out.exists(), "no destination on panic");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files after panic: {leftovers:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exported_frame_matches_direct_composition_within_threshold() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-render-compare-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let out = dir.join("compare.mp4");
        // A blue base with a centred half-size red solid: the solid's
        // transform must actually place the red rectangle (scale 0.5), not
        // wash the whole frame.
        let mut spec = RenderSpec::new(64, 48, 10.0);
        spec.duration = 0.3;
        spec.layers.push(RenderLayer::solid(
            "base",
            Rgba::new(0.2, 0.4, 0.8, 1.0),
            0.0,
            0.3,
        ));
        let mut mid = RenderLayer::solid("mid", Rgba::new(0.8, 0.2, 0.2, 1.0), 0.0, 0.3);
        mid.transform.scale = 0.5;
        spec.layers.push(mid);
        // Direct pixels first: centre is the red solid, corners are blue base.
        let mut comp = Compositor::new(spec.clone()).expect("comp");
        let direct = comp
            .render_frame(frame_time(0, 10.0), &mut NoFrames)
            .expect("direct frame");
        let centre = direct.get(32, 24);
        let corner = direct.get(2, 2);
        assert!(
            (centre.r - 0.8).abs() < 0.02
                && (centre.g - 0.2).abs() < 0.02
                && (centre.b - 0.2).abs() < 0.02,
            "centre must be the scaled red solid: {centre:?}"
        );
        assert!(
            (corner.r - 0.2).abs() < 0.02
                && (corner.g - 0.4).abs() < 0.02
                && (corner.b - 0.8).abs() < 0.02,
            "corner must be the blue base outside the solid: {corner:?}"
        );
        // Boundary pixel just inside/outside the 32x24 rectangle at 16..48 x 12..36.
        assert!(direct.get(18, 14).r > 0.7, "inside solid near corner");
        assert!(direct.get(14, 10).b > 0.7, "outside solid near corner");

        let options = options_for(&ffmpeg);
        let cancel = AtomicBool::new(false);
        let report = export_composed(&spec, &mut NoFrames, &out, &options, &mut |_| {}, &cancel)
            .expect("export");
        assert_eq!(report.frames, 3);
        let diff = compare_exported_frame(&ffmpeg, &out, 64, 48, 0.0, &direct).expect("compare");
        // H.264 at q 65 / crf 18 with 4:2:0 chroma: well under 10/255 mean.
        assert!(diff < 10.0, "mean abs diff exported vs direct: {diff:.3}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reframed_export_composes_on_the_cover_canvas_and_crops_like_the_preview() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-render-reframe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let out = dir.join("reframed.mp4");
        let _ = std::fs::remove_file(&out);

        // 64x36 project: a red full-frame solid with a blue 16x9 box on the
        // left edge (x -0.375, scale 0.25 on the 64x36 canvas -> x 0..16,
        // y 13.5..22.5). Reframe to 36x36 around the centre: cover canvas
        // 64x36, output window x 14..50.
        let make_spec = || {
            let mut spec = RenderSpec::new(64, 36, 10.0);
            spec.duration = 0.3;
            spec.layers.push(RenderLayer::solid(
                "base",
                Rgba::new(1.0, 0.0, 0.0, 1.0),
                0.0,
                0.3,
            ));
            let mut left = RenderLayer::solid("left", Rgba::new(0.0, 0.0, 1.0, 1.0), 0.0, 0.3);
            left.transform = crate::spec::TransformSpec {
                x: -0.375,
                y: 0.0,
                scale: 0.25,
                rotation: 0.0,
                opacity: 1.0,
            };
            spec.layers.push(left);
            spec.reframe = Some(crate::spec::ReframeOutput {
                width: 36,
                height: 36,
                center_x: 0.5,
                center_y: 0.5,
            });
            spec
        };
        let spec = make_spec();
        let mut comp = Compositor::new(spec.clone()).expect("comp");
        let direct = comp
            .render_frame(frame_time(0, 10.0), &mut NoFrames)
            .expect("direct frame");
        assert_eq!((direct.width, direct.height), (36, 36));
        assert!(
            direct.get(0, 18).b > 0.9 && direct.get(4, 18).r > 0.9,
            "window x 14..50: blue box at the left edge, red after: {:?} {:?}",
            direct.get(0, 18),
            direct.get(4, 18)
        );
        // Preview consistency: the same frame composed at project resolution
        // (what the preview shows) and cropped with reframe_centered has the
        // same geometry (flat colours here, so the near-identical window
        // differs only at the blue/red boundary's antialiasing).
        let mut preview_spec = spec.clone();
        preview_spec.reframe = None;
        let mut preview_comp = Compositor::new(preview_spec).expect("preview comp");
        let preview = preview_comp
            .render_frame(frame_time(0, 10.0), &mut NoFrames)
            .expect("preview frame");
        let cropped = crate::reframe::reframe_centered(&preview, 36, 36, 0.5, 0.5);
        assert!(
            mean_abs_diff(&direct, &cropped) < 2.0,
            "cover-canvas export vs preview crop: {:.3}",
            mean_abs_diff(&direct, &cropped)
        );

        let options = options_for(&ffmpeg);
        let cancel = AtomicBool::new(false);
        let report = export_composed(&spec, &mut NoFrames, &out, &options, &mut |_| {}, &cancel)
            .expect("export");
        assert_eq!((report.width, report.height), (36, 36));
        assert_eq!(report.frames, 3);
        let probe = editroom_export::ffprobe(&out, &ffmpeg).expect("ffprobe");
        let video = &probe.streams[0];
        assert_eq!((video.width, video.height), (Some(36), Some(36)));
        let diff = compare_exported_frame(&ffmpeg, &out, 36, 36, 0.0, &direct).expect("compare");
        assert!(diff < 10.0, "exported reframed frame diff: {diff:.3}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_errors_cleanly_when_ffmpeg_is_missing() {
        let spec = tiny_spec();
        let options = ExportOptions {
            ffmpeg: Some(PathBuf::from("/nonexistent/ffmpeg")),
            ..ExportOptions::default()
        };
        let cancel = AtomicBool::new(false);
        let err = export_composed(
            &spec,
            &mut NoFrames,
            Path::new("/tmp/never.mp4"),
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect_err("missing ffmpeg");
        assert!(matches!(err, RenderError::Export(_)));
    }

    /// An in/out range export composes the frames at
    /// `range_start + frame_time(i)` for `i in 0..frames` — not the
    /// timeline's frames from 0 (issue 25's range-limited compose). A
    /// red-then-green solid timeline exported over 0.5..1.5 s at 10 fps
    /// must give five red frames followed by five green ones.
    #[test]
    fn range_export_composes_the_requested_span_not_the_timeline_start() {
        let ffmpeg = require_ffmpeg();
        let dir = std::env::temp_dir().join(format!(
            "editroom-render-range-export-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let mut spec = RenderSpec::new(64, 48, 10.0);
        spec.duration = 2.0;
        let mut red = RenderLayer::solid("red", Rgba::new(1.0, 0.0, 0.0, 1.0), 0.0, 1.0);
        red.transform.opacity = 1.0;
        let mut green = RenderLayer::solid("green", Rgba::new(0.0, 1.0, 0.0, 1.0), 1.0, 1.0);
        green.transform.opacity = 1.0;
        spec.layers.push(red);
        spec.layers.push(green);

        let out = dir.join("range.mp4");
        let mut options = options_for(&ffmpeg);
        options.overwrite = true;
        options.range = Some((0.5, 1.5));
        let cancel = AtomicBool::new(false);
        let report = export_composed(&spec, &mut NoFrames, &out, &options, &mut |_| {}, &cancel)
            .expect("range export");
        assert_eq!(report.frames, 10, "0.5..1.5 s at 10 fps is 10 frames");

        let frames = decode_all_frames(&ffmpeg, &out, 64, 48);
        assert_eq!(frames.len(), 10, "range export has 10 frames");
        for (index, frame) in frames.iter().enumerate() {
            let (r, g, b) = frame_mean_rgb(frame);
            let timeline = 0.5 + index as f64 / 10.0;
            if index < 5 {
                assert!(
                    r > 0.8 && g < 0.2 && b < 0.2,
                    "frame {index} (timeline {timeline:.2}s) must be the red segment: ({r:.2}, {g:.2}, {b:.2})"
                );
            } else {
                assert!(
                    g > 0.8 && r < 0.2 && b < 0.2,
                    "frame {index} (timeline {timeline:.2}s) must be the green segment: ({r:.2}, {g:.2}, {b:.2})"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

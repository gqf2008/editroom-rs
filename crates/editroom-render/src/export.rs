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
//! Encoder selection for H.264 containers: `h264_videotoolbox` then
//! `libopenh264` (BSD), and nothing else — the GPL `libx264`/`libx265` and
//! `x265` encoders are never auto-selected (a machine that has neither h264
//! encoder fails with `Unsupported`). WebM uses `libvpx-vp9` → `libvpx` and
//! `libopus` → `opus` → `libvorbis` → `vorbis`. The crate never links FFmpeg
//! or any encoder itself; ffmpeg is a subprocess.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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

/// The encoder arguments for one video encoder name.
fn encoder_args(name: &str) -> Vec<&'static str> {
    match name {
        "h264_videotoolbox" => vec![
            "-c:v",
            "h264_videotoolbox",
            "-q:v",
            "65",
            "-pix_fmt",
            "yuv420p",
        ],
        "libopenh264" => vec![
            "-c:v",
            "libopenh264",
            "-b:v",
            "6000000",
            "-pix_fmt",
            "yuv420p",
        ],
        "libvpx-vp9" => vec![
            "-c:v",
            "libvpx-vp9",
            "-b:v",
            "0",
            "-crf",
            "32",
            "-pix_fmt",
            "yuv420p",
        ],
        "libvpx" => vec!["-c:v", "libvpx", "-b:v", "6000000", "-pix_fmt", "yuv420p"],
        _ => vec!["-pix_fmt", "yuv420p"],
    }
}

fn encoder_args_for(name: &str, container: Container) -> Result<Vec<String>> {
    let allowed = if container.is_webm() {
        ["libvpx-vp9", "libvpx"].as_slice()
    } else {
        ["h264_videotoolbox", "libopenh264"].as_slice()
    };
    if !allowed.contains(&name) {
        return Err(RenderError::Export(format!(
            "encoder {name} is not allowed for {} (allowed: {})",
            container.extension(),
            allowed.join(", ")
        )));
    }
    Ok(encoder_args(name).into_iter().map(str::to_string).collect())
}

/// Picks the video encoder: the explicit `preferred` name when given (must
/// be available and allowed for `container`), else `h264_videotoolbox` →
/// `libopenh264` for mp4/mov/mkv and `libvpx-vp9` → `libvpx` for webm.
/// GPL encoders (libx264/libx265/x265) are never selected.
pub fn select_encoder_for(
    ffmpeg: &Path,
    container: Container,
    preferred: Option<&str>,
) -> Result<(String, Vec<String>)> {
    let available = available_encoders(ffmpeg)?;
    let choose = |name: &str| available.iter().any(|e| e == name);
    let order: &[&str] = if container.is_webm() {
        &["libvpx-vp9", "libvpx"]
    } else {
        &["h264_videotoolbox", "libopenh264"]
    };
    let encoder = match preferred {
        Some(name) => {
            if !choose(name) {
                return Err(RenderError::Export(format!(
                    "requested encoder {name} is not available in {}",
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
                    "{} has none of {} for {} (GPL encoders are not used)",
                    ffmpeg.display(),
                    order.join(", "),
                    container.extension()
                ))
            })?
            .to_string(),
    };
    let args = encoder_args_for(&encoder, container)?;
    Ok((encoder, args))
}

/// Picks a video encoder for the default H.264 containers (mp4/mov/mkv):
/// `h264_videotoolbox` → `libopenh264`, else an error.
pub fn select_encoder(ffmpeg: &Path, preferred: Option<&str>) -> Result<(String, Vec<String>)> {
    select_encoder_for(ffmpeg, Container::Mp4, preferred)
}

fn audio_encoder_args(name: &str) -> Vec<String> {
    let bitrate = match name {
        "aac" => "192k",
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

fn audio_encoder_args_for(name: &str, container: Container) -> Result<Vec<String>> {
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
    Ok(audio_encoder_args(name))
}

/// Picks an audio encoder for a container: the explicit `preferred` name when
/// given, else `aac` for mp4/mov/mkv and `libopus` → `opus` → `libvorbis` →
/// `vorbis` for webm.
pub fn select_audio_encoder(
    ffmpeg: &Path,
    container: Container,
    preferred: Option<&str>,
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
    let args = audio_encoder_args_for(&encoder, container)?;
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
    let (encoder, enc_args) =
        select_encoder_for(&ffmpeg, options.container, options.encoder.as_deref())?;
    let audio_enc = if audio_abs.is_some() {
        Some(select_audio_encoder(
            &ffmpeg,
            options.container,
            options.audio_encoder.as_deref(),
        )?)
    } else {
        None
    };
    let fps = spec.fps;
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

    #[test]
    fn frame_time_samples_inside_each_output_frame() {
        assert!((frame_time(0, 30.0) - 1e-4).abs() < 1e-12);
        assert!((frame_time(30, 30.0) - 1.0001).abs() < 1e-9);
    }

    #[test]
    fn only_allowed_encoders_are_accepted_per_container() {
        // GPL encoders are refused outright, even when explicitly named.
        assert!(encoder_args_for("libx264", Container::Mp4).is_err());
        assert!(encoder_args_for("libx265", Container::Mp4).is_err());
        assert!(encoder_args_for("x265", Container::Mp4).is_err());
        assert!(encoder_args_for("h264_videotoolbox", Container::Mp4).is_ok());
        assert!(encoder_args_for("libopenh264", Container::Mkv).is_ok());
        assert!(encoder_args_for("h264_videotoolbox", Container::Webm).is_err());
        assert!(encoder_args_for("libvpx-vp9", Container::Webm).is_ok());
        assert!(encoder_args_for("libvpx", Container::Webm).is_ok());
        assert!(audio_encoder_args_for("aac", Container::Mp4).is_ok());
        assert!(audio_encoder_args_for("aac", Container::Webm).is_err());
        assert!(audio_encoder_args_for("libopus", Container::Webm).is_ok());
        assert!(audio_encoder_args_for("libopus", Container::Mov).is_err());
        assert_eq!(Container::Mkv.extension(), "mkv");
        assert_eq!(Container::Webm.extension(), "webm");
        assert!(Container::Webm.is_webm());
        assert!(!Container::Mp4.is_webm());
    }

    #[test]
    fn encoder_selection_prefers_videotoolbox_and_honours_explicit_choice() {
        let ffmpeg = require_ffmpeg();
        let available = available_encoders(&ffmpeg).expect("encoders");
        let (name, args) = select_encoder(&ffmpeg, None).expect("auto encoder");
        let expected = ["h264_videotoolbox", "libopenh264"]
            .into_iter()
            .find(|n| available.iter().any(|a| a == n))
            .expect("one h264 encoder");
        assert_eq!(name, expected);
        assert!(args.contains(&"-pix_fmt".to_string()));
        if available.iter().any(|a| a == "h264_videotoolbox") {
            let (explicit, _) =
                select_encoder(&ffmpeg, Some("h264_videotoolbox")).expect("explicit");
            assert_eq!(explicit, "h264_videotoolbox");
        }
        assert!(select_encoder(&ffmpeg, Some("not_a_real_encoder")).is_err());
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
        std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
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
}

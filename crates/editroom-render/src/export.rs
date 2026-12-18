//! Composed export: render every frame with the CPU [`Compositor`] and pipe
//! raw BGRA frames into an `ffmpeg` subprocess that encodes H.264 into mp4
//! or mov (no audio track; audio is mixed and merged by the audio pipeline).
//!
//! Process discipline, as `editroom-export` does it:
//! - the output is written to a fresh temporary file beside the destination
//!   and renamed over the destination only after ffmpeg exits 0 (atomic on
//!   the same filesystem); a failed or cancelled run removes the temporary
//!   and leaves an existing destination untouched;
//! - cancellation is checked before every frame and the child is killed and
//!   reaped on abort;
//! - ffmpeg's stderr is drained on its own thread so a chatty encoder cannot
//!   wedge the pipe; the error message carries what ffmpeg said.
//!
//! Encoder selection mirrors `editroom-export`'s strategy without touching
//! that crate's private helpers (see the delivery report's reuse section):
//! `h264_videotoolbox` on macOS when the installed ffmpeg advertises it,
//! then `libopenh264` (LGPL), and only as a last resort `libx264` (the same
//! fallback order `crates/editroom-export/src/plan.rs:537–563` uses). The
//! crate never links FFmpeg or any encoder itself; ffmpeg is a subprocess.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::compositor::{Compositor, FrameProvider};
use crate::error::{RenderError, Result};
use crate::frame::{Frame, mean_abs_diff};
use crate::spec::{Container, ExportOptions, ExportProgress, ExportReport, RenderSpec};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The timeline time sampled for output frame `index`: `index / fps` plus
/// the original compositor's 0.1 ms nudge (`TimelineCompositor.swift:249`,
/// `compositionTime + 1e-4`).
pub fn frame_time(index: u64, fps: f64) -> f64 {
    index as f64 / fps + 1e-4
}

/// Lists the encoders the given ffmpeg has (first word of each `-encoders`
/// line after the flag field).
pub fn available_encoders(ffmpeg: &Path) -> Result<Vec<String>> {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .map_err(|e| RenderError::Export(format!("running {}: {e}", ffmpeg.display())))?;
    if !output.status.success() {
        return Err(RenderError::Export(format!(
            "{} -encoders failed: {}",
            ffmpeg.display(),
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }
    let mut names = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut fields = line.split_whitespace();
        if let (Some(flags), Some(name)) = (fields.next(), fields.next())
            && flags.len() == 6
            && flags.starts_with('V')
        {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// The encoder arguments for one encoder name.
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
        "libx264" => vec![
            "-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p",
        ],
        _ => vec!["-pix_fmt", "yuv420p"],
    }
}

/// Picks the video encoder: the explicit `preferred` name when given (must
/// be available), else `h264_videotoolbox` → `libopenh264` → `libx264`.
pub fn select_encoder(ffmpeg: &Path, preferred: Option<&str>) -> Result<(String, Vec<String>)> {
    let available = available_encoders(ffmpeg)?;
    let choose = |name: &str| available.iter().any(|e| e == name);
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
        None => ["h264_videotoolbox", "libopenh264", "libx264"]
            .into_iter()
            .find(|name| choose(name))
            .ok_or_else(|| {
                RenderError::Export(format!(
                    "{} has none of h264_videotoolbox, libopenh264 or libx264",
                    ffmpeg.display()
                ))
            })?
            .to_string(),
    };
    let args = encoder_args(&encoder)
        .into_iter()
        .map(str::to_string)
        .collect();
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

fn kill_and_reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Composes and exports `spec` to `output`. The container extension should
/// match `options.container` (mp4/mov); ffmpeg infers it from the temp
/// path's extension, so the temp name keeps the destination extension. See
/// [`temp_output_path`].
///
/// `on_progress` runs on the calling thread after each frame is written.
/// When `cancel` becomes true the export stops, the child is killed and the
/// temporary output removed, returning [`RenderError::Cancelled`].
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
    let mut compositor = Compositor::new(spec.clone())?;
    let (encoder, enc_args) = select_encoder(&ffmpeg, options.encoder.as_deref())?;
    let fps = spec.fps;
    let total_frames = spec.total_frames();
    let duration = total_frames as f64 / fps;

    let output_abs = std::path::absolute(output).map_err(RenderError::Io)?;
    let temp = temp_output_path(&output_abs, options.container);
    let mut temp_guard = TempGuard::new(temp.clone());

    let mut command = Command::new(&ffmpeg);
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(["-f", "rawvideo", "-pix_fmt", "bgra"])
        .args(["-s", &format!("{}x{}", spec.width, spec.height)])
        .args(["-r", &fps_arg(fps), "-i", "-"])
        .arg("-an")
        .args(&enc_args)
        .args(["-movflags", "+faststart"])
        .arg(&temp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|e| RenderError::Export(format!("spawning {}: {e}", ffmpeg.display())))?;

    let stderr_pipe = child.stderr.take();
    let stderr_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let mut stdin = match child.stdin.take() {
        Some(stdin) => stdin,
        None => {
            kill_and_reap(&mut child);
            return Err(RenderError::Export("ffmpeg stdin was not piped".into()));
        }
    };

    let mut written_frames = 0u64;
    for index in 0..total_frames {
        if cancel.load(Ordering::SeqCst) {
            drop(stdin);
            kill_and_reap(&mut child);
            let _ = stderr_thread.join();
            return Err(RenderError::Cancelled);
        }
        let t = frame_time(index, fps);
        let frame = match compositor.render_frame(t, provider) {
            Ok(frame) => frame,
            Err(error) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                return Err(error);
            }
        };
        if frame.width != spec.width || frame.height != spec.height {
            drop(stdin);
            kill_and_reap(&mut child);
            let _ = stderr_thread.join();
            return Err(RenderError::Export(format!(
                "compositor returned {}x{} for a {}x{} export",
                frame.width, frame.height, spec.width, spec.height
            )));
        }
        if let Err(error) = stdin.write_all(&frame.data) {
            drop(stdin);
            let _ = child.wait();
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
        width: spec.width,
        height: spec.height,
        encoder,
        bytes,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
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
    use crate::frame::Rgba;
    use crate::spec::{ExportOptions, RenderLayer, RenderSpec};

    fn have_ffmpeg() -> Option<PathBuf> {
        editroom_export::locate_ffmpeg()
    }

    #[test]
    fn frame_time_samples_inside_each_output_frame() {
        assert!((frame_time(0, 30.0) - 1e-4).abs() < 1e-12);
        assert!((frame_time(30, 30.0) - 1.0001).abs() < 1e-9);
    }

    #[test]
    fn encoder_selection_prefers_videotoolbox_and_honours_explicit_choice() {
        let Some(ffmpeg) = have_ffmpeg() else {
            eprintln!("skipping encoder selection test: ffmpeg not found");
            return;
        };
        let available = available_encoders(&ffmpeg).expect("encoders");
        let (name, args) = select_encoder(&ffmpeg, None).expect("auto encoder");
        let expected = ["h264_videotoolbox", "libopenh264", "libx264"]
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

    #[test]
    fn export_writes_a_playable_mp4_atomically_with_progress_and_cancellation() {
        let Some(ffmpeg) = have_ffmpeg() else {
            eprintln!("skipping export test: ffmpeg not found");
            return;
        };
        let dir =
            std::env::temp_dir().join(format!("editroom-render-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let out = dir.join("out.mp4");
        let _ = std::fs::remove_file(&out);

        let mut spec = RenderSpec::new(64, 48, 10.0);
        spec.duration = 0.5;
        let mut layer = RenderLayer::solid("s", Rgba::new(1.0, 0.2, 0.1, 1.0), 0.0, 0.5);
        layer.transform.opacity = 1.0;
        spec.layers.push(layer);

        let options = ExportOptions {
            ffmpeg: Some(ffmpeg.clone()),
            encoder: None,
            container: Container::Mp4,
        };
        let cancel = AtomicBool::new(false);
        let mut progress = Vec::new();
        let report = export_composed(
            &spec,
            &mut crate::compositor::NoFrames,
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
            &mut crate::compositor::NoFrames,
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
            &mut crate::compositor::NoFrames,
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
    fn exported_frame_matches_direct_composition_within_threshold() {
        let Some(ffmpeg) = have_ffmpeg() else {
            eprintln!("skipping export pixel compare test: ffmpeg not found");
            return;
        };
        let dir =
            std::env::temp_dir().join(format!("editroom-render-compare-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let out = dir.join("compare.mp4");
        // A static two-colour split so the lossy H.264 encode still stays close.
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
        let options = ExportOptions {
            ffmpeg: Some(ffmpeg.clone()),
            encoder: None,
            container: Container::Mp4,
        };
        let cancel = AtomicBool::new(false);
        let report = export_composed(
            &spec,
            &mut crate::compositor::NoFrames,
            &out,
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect("export");
        assert_eq!(report.frames, 3);
        // Direct composition at t=0.0001 (the first exported frame's time).
        let mut comp = Compositor::new(spec.clone()).expect("comp");
        let direct = comp
            .render_frame(frame_time(0, 10.0), &mut crate::compositor::NoFrames)
            .expect("direct frame");
        let diff = compare_exported_frame(&ffmpeg, &out, 64, 48, 0.0, &direct).expect("compare");
        // H.264 at q 65 / crf 18 with 4:2:0 chroma: well under 10/255 mean.
        assert!(diff < 10.0, "mean abs diff exported vs direct: {diff:.3}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_errors_cleanly_when_ffmpeg_is_missing() {
        let spec = RenderSpec::new(4, 4, 10.0);
        spec_layers_noop(&spec);
        let options = ExportOptions {
            ffmpeg: Some(PathBuf::from("/nonexistent/ffmpeg")),
            encoder: None,
            container: Container::Mp4,
        };
        let cancel = AtomicBool::new(false);
        let err = export_composed(
            &spec,
            &mut crate::compositor::NoFrames,
            Path::new("/tmp/never.mp4"),
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect_err("missing ffmpeg");
        assert!(matches!(err, RenderError::Export(_)));
    }

    fn spec_layers_noop(_spec: &RenderSpec) {}
}

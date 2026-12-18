//! Composed export: the timeline rendered by the CPU compositor (grade, LUT,
//! transitions, overlays/PIP/alpha, titles, freeze/speed/ramp/reverse, shape
//! reframing) muxed with the DSP-mixed audio (gain, fades with curves, EQ,
//! mute/solo, duck-under, speed resampling, loudness target and true-peak
//! limiter) into mp4 / mov / mkv / webm through ffmpeg.
//!
//! The P1 [`Editor::start_export`] / [`Editor::start_export_with`] path is
//! unchanged (stream-copy or ffmpeg-filter reencode for simple timelines).
//! This module adds [`Editor::start_composed_export`], which returns the same
//! [`ExportJob`] handle: same progress / cancel / atomic rename / failure
//! cleanup / result-polling contract.
//!
//! Pipeline in the export thread:
//! 1. `editroom_render::render_spec_from_project` builds the render spec from
//!    the document snapshot (typed `grade`/`text`/`transform`/`transition_in`/
//!    `freeze`/`ramp`/`reversed` fields, hidden video tracks skipped).
//! 2. `editroom_export::audio_render_plan` + `render_audio` decode the audible
//!    audio clips, mix, measure EBU R128 and normalise to the loudness target
//!    / true-peak ceiling; the 48 kHz stereo float WAV is written beside the
//!    output (removed on every exit path).
//! 3. `editroom_render::export_composed` composes each frame, reframes it to
//!    the output shape and pipes BGRA frames + the WAV into ffmpeg (H.264:
//!    `h264_videotoolbox` → `libopenh264`, never x264/x265; WebM: VP9/VP8 +
//!    Opus/Vorbis). The output is written to a temp file and renamed atomically.
//!
//! Codec choice follows the repository rule: no GPL encoder enters the
//! product path. `editroom-render::export_composed` checks the encoder list
//! itself and fails with `export: ... has none of ...` when the machine's
//! ffmpeg lacks an allowed encoder.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use editroom_export::{
    Container, ExportError, ExportOptions, ExportReport, Reframe, Shape, Strategy,
};
use editroom_project::{ExportFormat, ExportSettings, ExportShape, Project};
use editroom_render::{MediaProvider, ReframeOutput, RenderError, render_spec_from_project};

use crate::Editor;
use crate::error::EditorError;
use crate::export_job::{ExportJob, ExportState};
use crate::jobs::try_spawn;

static WAV_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Options for [`Editor::start_composed_export`]: the output container,
/// shape/reframing, audio loudness, an optional timeline range, overwrite
/// permission and extra protected paths.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposedExportOptions {
    /// Output container: mp4 / mov / mkv (H.264 + AAC) or webm (VP9/VP8 +
    /// Opus/Vorbis).
    pub container: Container,
    /// Output shape, height and reframe crop centre (the export sheet's
    /// `shape` / `height` / `reframe`).
    pub reframe: Reframe,
    /// Target integrated loudness in LUFS (`None` leaves levels as they are).
    pub loudness_lufs: Option<f64>,
    /// True-peak ceiling in dBTP (`None` uses the lossy default −1.5 dBTP).
    pub true_peak_db: Option<f64>,
    /// Include the mixed audio stream (default true).
    pub include_audio: bool,
    /// Timeline range `(start, end)` in seconds; `None` exports the whole
    /// composition. The in/out points are used by
    /// [`ComposedExportOptions::from_settings`] when `rangeOnly` is set.
    pub range: Option<(f64, f64)>,
    /// Replace an existing destination file (default false).
    pub overwrite: bool,
    /// Extra paths that must never be written over (the project file and
    /// media assets are always protected).
    pub protected_paths: Vec<PathBuf>,
    /// Explicit video encoder name (must be allowed for the container).
    pub encoder: Option<String>,
    /// Explicit audio encoder name (must be allowed for the container).
    pub audio_encoder: Option<String>,
    /// Explicit ffmpeg binary; `None` locates one.
    pub ffmpeg: Option<PathBuf>,
}

impl Default for ComposedExportOptions {
    fn default() -> Self {
        ComposedExportOptions {
            container: Container::Mp4,
            reframe: Reframe::default(),
            loudness_lufs: None,
            true_peak_db: None,
            include_audio: true,
            range: None,
            overwrite: false,
            protected_paths: Vec::new(),
            encoder: None,
            audio_encoder: None,
            ffmpeg: None,
        }
    }
}

impl ComposedExportOptions {
    /// Builds composed-export options from the editor's [`ExportSettings`]
    /// (the same sheet the GUI and CLI show): format → container, shape /
    /// height / custom size → reframe, loudness / true peak, `rangeOnly` →
    /// the project's in/out range.
    ///
    /// Refuses what the composed path does not offer: WAV/FCPXML formats
    /// (no video container), an explicit normalized `crop` rectangle (only
    /// shape / reframe centre are supported).
    pub fn from_settings(
        settings: &ExportSettings,
        project: &Project,
    ) -> Result<ComposedExportOptions, EditorError> {
        let container = match settings.format {
            ExportFormat::Mp4 => Container::Mp4,
            ExportFormat::Wav | ExportFormat::Fcpxml => {
                return Err(EditorError::Unsupported(format!(
                    "the composed export writes video containers (mp4/mov/mkv/webm); the {:?} format is not available",
                    settings.format
                )));
            }
        };
        if let Some(crop) = settings.crop {
            return Err(EditorError::Unsupported(format!(
                "an explicit crop rectangle ({}, {}, {}, {}) is not supported by the composed export; use shape and the reframe centre",
                crop.x, crop.y, crop.width, crop.height
            )));
        }
        let shape = match settings.custom_size {
            Some((width, height)) => Shape::Custom { width, height },
            None => match settings.shape {
                ExportShape::Original => Shape::Original,
                ExportShape::Vertical => Shape::Vertical,
                ExportShape::Square => Shape::Square,
                ExportShape::Portrait => Shape::Portrait,
            },
        };
        let reframe = Reframe {
            shape,
            height: if settings.custom_size.is_some() {
                None
            } else {
                settings.height
            },
            center_x: settings.reframe.0,
            center_y: settings.reframe.1,
        };
        let range = if settings.range_only {
            let start = project.in_point.unwrap_or(0.0).max(0.0);
            let end = project.out_point.unwrap_or_else(|| project.duration());
            Some((start, end))
        } else {
            None
        };
        Ok(ComposedExportOptions {
            container,
            reframe,
            loudness_lufs: settings.loudness,
            true_peak_db: settings.true_peak_db,
            include_audio: settings.include_audio,
            range,
            ..ComposedExportOptions::default()
        })
    }
}

/// Removes the temporary audio WAV on every exit path.
struct WavGuard {
    path: Option<PathBuf>,
}

impl WavGuard {
    fn new(path: PathBuf) -> WavGuard {
        WavGuard { path: Some(path) }
    }
}

impl Drop for WavGuard {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn temp_wav_path(output: &Path) -> PathBuf {
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let name = output
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out".to_string());
    let counter = WAV_COUNTER.fetch_add(1, Ordering::SeqCst);
    parent.join(format!(
        ".{name}.{}.{}.audio.wav",
        std::process::id(),
        counter
    ))
}

/// Compares two paths for "same file": canonical (dev/ino-resolving) when
/// both exist, otherwise canonical parent + file name, case-folded so macOS
/// and Windows case variants cannot slip past the guard.
fn paths_same(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    let normalized = |p: &Path| -> Option<PathBuf> {
        let abs = std::path::absolute(p).ok()?;
        let parent = abs.parent()?;
        let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        Some(parent.join(abs.file_name()?))
    };
    match (normalized(a), normalized(b)) {
        (Some(a), Some(b)) => {
            a == b || a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        }
        _ => false,
    }
}

fn render_container(container: Container) -> editroom_render::Container {
    match container {
        Container::Mp4 => editroom_render::Container::Mp4,
        Container::Mov => editroom_render::Container::Mov,
        Container::Mkv => editroom_render::Container::Mkv,
        Container::Webm => editroom_render::Container::Webm,
    }
}

impl Editor {
    /// Starts composing and exporting the timeline as it is now to `output`,
    /// with the full P2 pipeline (see the module docs), returning the same
    /// [`ExportJob`] handle as [`Editor::start_export_with`].
    ///
    /// Target checks happen here, before the thread starts: a directory, the
    /// project file, any library media asset, any `options.protected_paths`
    /// entry, or an existing file when `options.overwrite` is false are
    /// refused. The write itself goes to a temporary file beside the target
    /// and is renamed over it only when ffmpeg succeeded.
    pub fn start_composed_export(
        &mut self,
        output: PathBuf,
        options: ComposedExportOptions,
    ) -> Result<ExportJob, EditorError> {
        if self.export.as_ref().is_some_and(ExportJob::is_finished) {
            self.export = None;
        }
        if let Some(running) = &self.export {
            return Err(EditorError::Busy(format!(
                "an export to {} is already running",
                running.output().display()
            )));
        }
        let target = std::path::absolute(&output)?;
        if target.is_dir() {
            return Err(EditorError::Unsupported(format!(
                "export target {} is a directory",
                target.display()
            )));
        }
        let mut protected: Vec<PathBuf> = options.protected_paths.clone();
        if let Some(project) = self.project_path.as_deref() {
            let project = std::path::absolute(project)?;
            if paths_same(&project, &target) {
                return Err(EditorError::Unsupported(format!(
                    "refusing to export over the project file {}",
                    target.display()
                )));
            }
            protected.push(project);
        }
        for asset in &self.project.assets {
            let asset_path = Path::new(asset.url());
            if paths_same(asset_path, &target) {
                return Err(EditorError::Unsupported(format!(
                    "refusing to export over source media {}",
                    target.display()
                )));
            }
            if let Ok(abs) = std::path::absolute(asset_path) {
                protected.push(abs);
            }
        }
        for extra in &options.protected_paths {
            if paths_same(extra, &target) {
                return Err(EditorError::Unsupported(format!(
                    "refusing to export over protected file {}",
                    target.display()
                )));
            }
        }
        if target.exists() && !options.overwrite {
            return Err(EditorError::Unsupported(format!(
                "export target {} already exists; choose another path or pass overwrite",
                target.display()
            )));
        }
        let ffmpeg = match &options.ffmpeg {
            Some(path) => path.clone(),
            None => editroom_export::locate_ffmpeg()
                .ok_or(EditorError::Export(ExportError::FfmpegNotFound))?,
        };
        if !ffmpeg.is_file() {
            return Err(EditorError::Export(ExportError::FfmpegNotFound));
        }
        let state = Arc::new(ExportState::new(target));
        let thread = try_spawn("editroom-editor-composed-export", {
            let state = Arc::clone(&state);
            let project = self.project.clone();
            let options = options.clone();
            move || {
                let outcome =
                    export_composed_project(&state, &project, &options, &ffmpeg, &protected);
                state.finish(outcome);
            }
        })
        .map_err(|error| {
            eprintln!("editroom-editor: cannot start the composed export thread: {error}");
            EditorError::Io(error)
        })?;
        if let Ok(mut slot) = state.thread.lock() {
            *slot = Some(thread);
        }
        let job = ExportJob::from_state(Arc::clone(&state));
        self.export = Some(job.clone());
        Ok(job)
    }

    /// [`Editor::start_composed_export`] with the options built from the
    /// editor's current [`ExportSettings`] and the project's in/out range
    /// (see [`ComposedExportOptions::from_settings`]).
    pub fn start_composed_export_from_settings(
        &mut self,
        output: PathBuf,
        overwrite: bool,
    ) -> Result<ExportJob, EditorError> {
        let mut options =
            ComposedExportOptions::from_settings(&self.export_settings, &self.project)?;
        options.overwrite = overwrite;
        self.start_composed_export(output, options)
    }
}

/// The composed export body, run on the export thread.
fn export_composed_project(
    state: &Arc<ExportState>,
    project: &Project,
    options: &ComposedExportOptions,
    ffmpeg: &Path,
    protected: &[PathBuf],
) -> Result<ExportReport, EditorError> {
    if project.hdr == Some(true) {
        return Err(EditorError::Unsupported(
            "the project is HDR (hdr = true); the composed export writes SDR Rec.709 only".into(),
        ));
    }
    let spec = render_spec_from_project(project)?;
    let fps = spec.fps;
    let (range_start, frames) = match options.range {
        Some((start, end)) => {
            if !start.is_finite() || !end.is_finite() || start < 0.0 {
                return Err(EditorError::Unsupported(format!(
                    "export range {start}..{end} is not a finite non-negative range"
                )));
            }
            if end <= start {
                return Err(EditorError::Unsupported(
                    "export range is empty (end <= start); nothing to export".into(),
                ));
            }
            let frames = ((end - start) * fps).round();
            if !frames.is_finite() || frames < 1.0 {
                return Err(EditorError::Unsupported(
                    "export range is shorter than one frame".into(),
                ));
            }
            (start, frames as u64)
        }
        None => {
            let total = spec.total_frames();
            if total == 0 {
                return Err(EditorError::Unsupported(
                    "nothing to export: the timeline is empty".into(),
                ));
            }
            (0.0, total)
        }
    };
    let duration = frames as f64 / fps;
    let timeline_range = (range_start, range_start + duration);

    let (out_width, out_height) = options.reframe.render_size(project.width, project.height);
    if !options.reframe.center_x.is_finite() || !options.reframe.center_y.is_finite() {
        return Err(EditorError::Unsupported(format!(
            "reframe centre ({}, {}) is not finite",
            options.reframe.center_x, options.reframe.center_y
        )));
    }
    let center_x = options.reframe.center_x.clamp(0.0, 1.0);
    let center_y = options.reframe.center_y.clamp(0.0, 1.0);

    let export_options = ExportOptions {
        container: options.container,
        loudness_lufs: options.loudness_lufs,
        true_peak_db: options.true_peak_db,
        reframe: options.reframe,
        include_audio: options.include_audio,
    };
    let (audio_plan, _mix_notes) =
        editroom_export::audio_render_plan(project, &export_options, Some(timeline_range))?;
    let mut audio_report = None;
    let mut wav_path = None;
    let mut _wav_guard = None;
    if let Some(plan) = audio_plan {
        let (samples, report) = editroom_export::render_audio(&plan, &state.cancelled)?;
        audio_report = Some(report);
        if !samples.is_empty() {
            let path = temp_wav_path(&state.output);
            editroom_export::write_wav_f32(&path, &samples, 48_000, 2).map_err(EditorError::Io)?;
            _wav_guard = Some(WavGuard::new(path.clone()));
            wav_path = Some(path);
        }
    }

    let render_options = editroom_render::ExportOptions {
        ffmpeg: Some(ffmpeg.to_path_buf()),
        encoder: options.encoder.clone(),
        audio_encoder: options.audio_encoder.clone(),
        container: render_container(options.container),
        audio: wav_path,
        range: Some(timeline_range),
        reframe: Some(ReframeOutput {
            width: out_width,
            height: out_height,
            center_x,
            center_y,
        }),
        overwrite: options.overwrite,
        protected_paths: protected.to_vec(),
    };
    let progress_state = Arc::clone(state);
    let mut reported = 0u32;
    let mut on_progress = |progress: editroom_render::ExportProgress| {
        let total = progress.total_frames.max(1) as f64;
        let per_mille = ((progress.frame as f64 / total).clamp(0.0, 1.0) * 1000.0) as u32;
        if per_mille > reported {
            reported = per_mille;
            progress_state.progress.store(per_mille, Ordering::SeqCst);
        }
    };
    let mut provider = MediaProvider::new(Some(ffmpeg.to_path_buf()));
    let report = editroom_render::export_composed(
        &spec,
        &mut provider,
        &state.output,
        &render_options,
        &mut on_progress,
        &state.cancelled,
    )
    .map_err(|error| match error {
        RenderError::Cancelled => EditorError::Export(ExportError::Cancelled),
        other => EditorError::Render(other),
    })?;
    let output = editroom_export::ffprobe(&report.output, ffmpeg).ok();
    Ok(ExportReport {
        strategy: Strategy::Reencode {
            video_encoder: report.encoder,
        },
        command: report.command,
        elapsed: Duration::from_secs_f64(report.elapsed_ms / 1000.0),
        output,
        audio: audio_report,
    })
}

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
//! 2. `editroom_export::audio_render_plan` + `render_audio_wav` decode the
//!    audible audio clips, mix, measure EBU R128 and normalise to the loudness
//!    target / true-peak ceiling as a stream (bounded memory, issue 9); the
//!    48 kHz stereo float WAV is written beside the output (removed on every
//!    exit path).
//! 3. `editroom_render::export_composed_with` composes each frame, reframes it
//!    to the output shape and pipes BGRA frames + the WAV into ffmpeg with the
//!    export sheet's codec and quality (`RateControl`; H.264:
//!    `h264_videotoolbox` → `libopenh264`; HEVC: `hevc_videotoolbox` only; WebM:
//!    VP9/VP8 + Opus/Vorbis; never x264/x265). The output is written to a temp
//!    file and renamed atomically.
//!
//! [`Editor::start_wav_export`] is the audio-only sibling (the MCP `export`
//! tool's `format: "audio"`): same job handle, same cancellation and atomic
//! rename, writing the DSP mix straight into a WAV.
//!
//! Codec choice follows the repository rule: no GPL encoder enters the
//! product path. `editroom-render::export_composed_with` checks the encoder
//! list itself and fails with `export: ... has none of ...` when the machine's
//! ffmpeg lacks an allowed encoder (HEVC without `hevc_videotoolbox` reports
//! "HEVC export is not available" and why).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use editroom_export::{
    Container, ExportError, ExportOptions, ExportReport, Reframe, Shape, Strategy, paths_same,
};
use editroom_project::{
    ExportCodec, ExportFormat, ExportQuality, ExportSettings, ExportShape, Project,
};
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
    /// Video codec (the export sheet's `codec`): H.264, or HEVC through
    /// VideoToolbox (`hevc_videotoolbox`; unavailable machines fail with a
    /// clear error — the GPL x265 encoders are never used).
    pub codec: ExportCodec,
    /// Quality tier (the export sheet's `quality`): mapped to the video
    /// encoder's rate control and the AAC bitrate.
    pub quality: ExportQuality,
    /// Explicit ffmpeg binary; `None` locates one.
    pub ffmpeg: Option<PathBuf>,
    /// Laid-out caption blocks to draw over the picture (from the project's
    /// transcript words via `CaptionLayout::blocks`); `None` draws no
    /// captions and leaves the composition unchanged. The style and the
    /// hidden flag still come from the project's caption track
    /// (`editroom_render::caption_overlay`: a hidden track draws nothing).
    /// Captions are composited on the output frame after any reframe crop.
    pub caption_blocks: Option<Vec<editroom_project::CaptionBlock>>,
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
            codec: ExportCodec::H264,
            quality: ExportQuality::High,
            ffmpeg: None,
            caption_blocks: None,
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
            codec: settings.codec,
            quality: settings.quality,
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

    /// Keeps the file (it was renamed into place).
    fn disarm(&mut self) {
        self.path = None;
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

fn render_container(container: Container) -> editroom_render::Container {
    match container {
        Container::Mp4 => editroom_render::Container::Mp4,
        Container::Mov => editroom_render::Container::Mov,
        Container::Mkv => editroom_render::Container::Mkv,
        Container::Webm => editroom_render::Container::Webm,
    }
}

impl Editor {
    /// The checks every export target gets, before any thread starts: a
    /// directory, the project file, any library media asset, any
    /// `protected_paths` entry, or an existing file when `overwrite` is
    /// false are refused. Returns the absolute target and the protected
    /// list (with the project file and the assets added).
    fn check_export_target(
        &self,
        output: &Path,
        protected_paths: &[PathBuf],
        overwrite: bool,
    ) -> Result<(PathBuf, Vec<PathBuf>), EditorError> {
        let target = std::path::absolute(output)?;
        if target.is_dir() {
            return Err(EditorError::Unsupported(format!(
                "export target {} is a directory",
                target.display()
            )));
        }
        let mut protected: Vec<PathBuf> = protected_paths.to_vec();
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
        for extra in protected_paths {
            if paths_same(extra, &target) {
                return Err(EditorError::Unsupported(format!(
                    "refusing to export over protected file {}",
                    target.display()
                )));
            }
        }
        if target.exists() && !overwrite {
            return Err(EditorError::Unsupported(format!(
                "export target {} already exists; choose another path or pass overwrite",
                target.display()
            )));
        }
        Ok((target, protected))
    }

    /// Reserves the export slot for a new job.
    fn reserve_export_slot(&mut self) -> Result<(), EditorError> {
        if self.export.as_ref().is_some_and(ExportJob::is_finished) {
            self.export = None;
        }
        if let Some(running) = &self.export {
            return Err(EditorError::Busy(format!(
                "an export to {} is already running",
                running.output().display()
            )));
        }
        Ok(())
    }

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
        self.reserve_export_slot()?;
        let (target, protected) =
            self.check_export_target(&output, &options.protected_paths, options.overwrite)?;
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

    /// Starts exporting the timeline's DSP audio mix to a 32-bit float WAV
    /// at `output`, on the export thread, with the same [`ExportJob`]
    /// semantics as the video export: progress, cancellation (`ExportJob::cancel`
    /// stops the render and leaves no partial file), atomic rename into
    /// place, failure cleanup and result polling. This is what the MCP
    /// `export` tool's `format: "audio"` runs for `wait: false`,
    /// `timeout_seconds` and `export_status`.
    ///
    /// The options used are `loudness_lufs`, `true_peak_db`, `include_audio`
    /// (must be true), `range` (the range to render), `overwrite` and
    /// `protected_paths`; the video options (container, codec, quality,
    /// reframe, encoders) do not apply to a WAV. The mix is streamed
    /// straight into the file, so its memory does not grow with the
    /// timeline's length.
    pub fn start_wav_export(
        &mut self,
        output: PathBuf,
        options: ComposedExportOptions,
    ) -> Result<ExportJob, EditorError> {
        if !options.include_audio {
            return Err(EditorError::Unsupported(
                "include_audio: false leaves nothing to write for an audio export".into(),
            ));
        }
        if !self
            .project
            .clips
            .iter()
            .any(|clip| clip.kind == editroom_project::ClipKind::Audio)
        {
            return Err(EditorError::Unsupported(
                "There's no sound on the timeline.".into(),
            ));
        }
        self.reserve_export_slot()?;
        let (target, _protected) =
            self.check_export_target(&output, &options.protected_paths, options.overwrite)?;
        let state = Arc::new(ExportState::new(target));
        let thread = try_spawn("editroom-editor-wav-export", {
            let state = Arc::clone(&state);
            let project = self.project.clone();
            let options = options.clone();
            move || {
                let outcome = export_wav_project(&state, &project, &options);
                state.finish(outcome);
            }
        })
        .map_err(|error| {
            eprintln!("editroom-editor: cannot start the audio export thread: {error}");
            EditorError::Io(error)
        })?;
        if let Ok(mut slot) = state.thread.lock() {
            *slot = Some(thread);
        }
        let job = ExportJob::from_state(Arc::clone(&state));
        self.export = Some(job.clone());
        Ok(job)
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
    let mut spec = render_spec_from_project(project)?;
    // Captions: laid out by the caller from the file transcripts (the editor
    // core holds no analysis cache). The overlay respects the track's
    // visibility and carries its style into the compositor, which draws the
    // blocks on the output frame after any reframe crop.
    if let Some(blocks) = &options.caption_blocks {
        spec.captions = editroom_render::caption_overlay(project, blocks.clone());
    }
    // Detect HLG / PQ / Log source colour from each media file's tags so the
    // compositor converts HDR to SDR Rec.709 before grading.
    let colour_notes = editroom_render::probe_source_colors(&mut spec, ffmpeg);
    for note in &colour_notes {
        eprintln!("editroom-editor: source colour: {note}");
    }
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
        codec: ExportCodec::H264,
        quality: ExportQuality::High,
    };
    let (audio_plan, _mix_notes) =
        editroom_export::audio_render_plan(project, &export_options, Some(timeline_range))?;
    let mut audio_report = None;
    let mut wav_path = None;
    let mut _wav_guard = None;
    if let Some(plan) = audio_plan {
        // Streamed straight into the temporary WAV (the mix is never held
        // in memory: issue 9). The audio stage reports the first 10 % of the
        // job's progress, the video frames the rest.
        if editroom_export::render_frames(&plan) > 0 {
            let path = temp_wav_path(&state.output);
            // The guard exists before the write, so a failed or partial
            // write still removes the temporary WAV.
            let guard = WavGuard::new(path.clone());
            let progress_state = Arc::clone(state);
            let report = editroom_export::render_audio_wav(
                &plan,
                &state.cancelled,
                &path,
                state.output.parent(),
                &mut |fraction| {
                    let per_mille = (fraction.clamp(0.0, 1.0) * 100.0) as u32;
                    if per_mille > progress_state.progress.load(Ordering::SeqCst) {
                        progress_state.progress.store(per_mille, Ordering::SeqCst);
                    }
                },
            )?;
            audio_report = Some(report);
            _wav_guard = Some(guard);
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
    let mut reported = state.progress.load(Ordering::SeqCst);
    let mut on_progress = |progress: editroom_render::ExportProgress| {
        let total = progress.total_frames.max(1) as f64;
        // The video frames fill the last 90 % (the audio stage took 10 %).
        let per_mille = 100 + ((progress.frame as f64 / total).clamp(0.0, 1.0) * 900.0) as u32;
        if per_mille > reported {
            reported = per_mille;
            progress_state.progress.store(per_mille, Ordering::SeqCst);
        }
    };
    let mut provider = MediaProvider::with_reverse_config(
        Some(ffmpeg.to_path_buf()),
        editroom_render::ReverseBufferConfig::with_external_spill_dir(
            editroom_render::DEFAULT_REVERSE_MEMORY_BYTES,
        ),
    );
    let report = editroom_render::export_composed_with(
        &spec,
        &mut provider,
        &state.output,
        &render_options,
        editroom_render::RateControl::new(options.codec, options.quality),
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

/// The WAV export body, run on the export thread: plan the DSP mix, stream
/// it into a temporary WAV beside the target (progress 0..1000 per-mille)
/// and rename it into place. Removes the temporary on every failure path.
fn export_wav_project(
    state: &Arc<ExportState>,
    project: &Project,
    options: &ComposedExportOptions,
) -> Result<ExportReport, EditorError> {
    let started = std::time::Instant::now();
    let export_options = ExportOptions {
        container: Container::Mp4,
        loudness_lufs: options.loudness_lufs,
        true_peak_db: options.true_peak_db,
        reframe: Reframe::default(),
        include_audio: true,
        codec: ExportCodec::H264,
        quality: ExportQuality::High,
    };
    // Same range rule as the video path: `options.range` when the caller
    // asked for a range (the export sheet's `rangeOnly`), otherwise the
    // whole timeline — never the project's in/out points implicitly (a WAV
    // export without `range_only` is the complete sound, as it was before
    // the audio job existed and as a video export is).
    let range = options.range.or(Some((0.0, project.duration())));
    let (plan, _notes) = editroom_export::audio_render_plan(project, &export_options, range)?;
    let Some(plan) = plan else {
        return Err(EditorError::Unsupported(
            "There's no sound on the timeline.".into(),
        ));
    };
    let parent = state
        .output
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent)?;
    let stem = state
        .output
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".to_owned());
    let counter = WAV_COUNTER.fetch_add(1, Ordering::SeqCst);
    let temp = parent.join(format!(".{stem}.{}.{counter}.part.wav", std::process::id()));
    let mut guard = WavGuard::new(temp.clone());
    let progress_state = Arc::clone(state);
    let audio_report = editroom_export::render_audio_wav(
        &plan,
        &state.cancelled,
        &temp,
        Some(&parent),
        &mut |fraction| {
            let per_mille = (fraction.clamp(0.0, 1.0) * 1000.0) as u32;
            if per_mille > progress_state.progress.load(Ordering::SeqCst) {
                progress_state.progress.store(per_mille, Ordering::SeqCst);
            }
        },
    )?;
    if state.cancelled.load(Ordering::SeqCst) {
        return Err(EditorError::Export(ExportError::Cancelled));
    }
    if state.output.exists() && options.overwrite {
        // Windows refuses a rename over an existing file.
        let _ = std::fs::remove_file(&state.output);
    }
    std::fs::rename(&temp, &state.output)?;
    guard.disarm();
    let output = editroom_export::locate_ffmpeg()
        .and_then(|ffmpeg| editroom_export::ffprobe(&state.output, &ffmpeg).ok());
    Ok(ExportReport {
        strategy: Strategy::Reencode {
            video_encoder: editroom_export::AUDIO_MIX_ENCODER.to_owned(),
        },
        command: Vec::new(),
        elapsed: started.elapsed(),
        output,
        audio: Some(audio_report),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// A `seconds`-long 48 kHz mono PCM WAV.
    fn write_wav(path: &Path, seconds: f64) {
        let rate = 48_000u32;
        let frames = (seconds * f64::from(rate)) as usize;
        let mut data = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (2.0 * std::f64::consts::PI * 440.0 * i as f64 / f64::from(rate)).sin() * 0.4;
            data.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
        }
        let data_bytes = data.len() as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.extend_from_slice(&data);
        std::fs::write(path, out).expect("write wav");
    }

    fn scratch(name: &str) -> PathBuf {
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-editor-tests").join(format!(
            "wav-export-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// An editor holding a project with one `seconds`-long audio clip on A1.
    fn editor_with_audio(name: &str, seconds: f64) -> (Editor, PathBuf) {
        let (mut project, dir, wav) = audio_project(name, seconds);
        add_audio_clip(&mut project, &wav, seconds);
        let room = dir.join("e.room");
        project.save(&room).expect("save project");
        (Editor::open(&room).expect("open project"), dir)
    }

    fn audio_project(name: &str, seconds: f64) -> (Project, PathBuf, PathBuf) {
        let dir = scratch(name);
        let wav = dir.join("tone.wav");
        write_wav(&wav, seconds);
        (Project::new(320, 240, 30.0), dir, wav)
    }

    fn add_audio_clip(project: &mut Project, wav: &Path, seconds: f64) {
        let asset = editroom_project::MediaAsset {
            id: crate::import::fresh_id(),
            path: wav.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name: "tone".to_owned(),
            kind: editroom_project::MediaKind::Audio,
            duration: seconds,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        };
        let asset_id = asset.id;
        project.assets = vec![asset];
        let v1 = project.video_tracks[0].id;
        let a1 = project.audio_tracks[0].id;
        project.append_asset(asset_id, v1, a1).expect("audio clip");
    }

    #[test]
    fn wav_export_job_writes_the_mix_and_reports_its_facts() {
        let (mut editor, dir) = editor_with_audio("ok", 1.0);
        let out = dir.join("mix.wav");
        let options = ComposedExportOptions {
            loudness_lufs: Some(-14.0),
            ..ComposedExportOptions::default()
        };
        let job = editor
            .start_wav_export(out.clone(), options)
            .expect("start wav export");
        let report = job.wait().expect("wav export succeeds").clone();
        assert_eq!(job.progress(), 1.0);
        assert!(matches!(
            &report.strategy,
            Strategy::Reencode { video_encoder } if video_encoder == editroom_export::AUDIO_MIX_ENCODER
        ));
        assert!(report.command.is_empty());
        let audio = report.audio.expect("audio report");
        assert_eq!(audio.frames, 48_000);
        assert!(audio.normalized);
        let probed = report.output.expect("ffprobe summary");
        assert_eq!(probed.streams[0].codec, "pcm_f32le");
        assert!((probed.duration - 1.0).abs() < 0.05, "{}", probed.duration);
        assert!(out.is_file() && std::fs::metadata(&out).expect("meta").len() > 48_000 * 8);
        // No temporary part file left beside the output.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".part.wav"))
            })
            .collect();
        assert!(leftovers.is_empty(), "part files left: {leftovers:?}");
        // The slot is free again and an existing target needs overwrite.
        let error = editor
            .start_wav_export(out.clone(), ComposedExportOptions::default())
            .expect_err("existing target refused");
        assert!(error.to_string().contains("already exists"), "{error}");
        let overwrite = ComposedExportOptions {
            overwrite: true,
            ..ComposedExportOptions::default()
        };
        let job = editor
            .start_wav_export(out.clone(), overwrite)
            .expect("overwrite starts");
        job.wait().expect("overwrite succeeds");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_export_job_cancels_cleanly_and_needs_audio() {
        let (mut editor, dir) = editor_with_audio("cancel", 1.0);
        let out = dir.join("cancelled.wav");
        let job = editor
            .start_wav_export(out.clone(), ComposedExportOptions::default())
            .expect("start wav export");
        job.cancel();
        let error = job.wait().expect_err("cancelled export fails");
        assert!(
            matches!(error, EditorError::Export(ExportError::Cancelled)),
            "{error}"
        );
        assert!(!out.exists(), "no output after cancel");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".part.wav"))
            })
            .collect();
        assert!(leftovers.is_empty(), "part files left: {leftovers:?}");
        // A silent timeline has nothing to write.
        let silent = Project::new(320, 240, 30.0);
        let room = dir.join("silent.room");
        silent.save(&room).expect("save silent project");
        let mut silent_editor = Editor::open(&room).expect("open silent project");
        let error = silent_editor
            .start_wav_export(dir.join("silent.wav"), ComposedExportOptions::default())
            .expect_err("no audio clips");
        assert!(error.to_string().contains("no sound"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_export_without_a_range_is_the_whole_timeline_even_with_in_out_points() {
        // The project has a 4 s clip and in/out points at 1..2 s. A WAV
        // export without `range_only` (no `range`) must be the complete 4 s
        // sound, as a video export and the pre-job MCP audio export were;
        // `range_only` (an explicit range) exports just 1..2 s.
        let (mut project, dir, wav) = audio_project("range", 4.0);
        add_audio_clip(&mut project, &wav, 4.0);
        project.set_in_point(Some(1.0));
        project.set_out_point(Some(2.0));
        let room = dir.join("e.room");
        project.save(&room).expect("save project");
        let mut editor = Editor::open(&room).expect("open project");

        let whole = dir.join("whole.wav");
        let job = editor
            .start_wav_export(whole.clone(), ComposedExportOptions::default())
            .expect("start whole wav export");
        let report = job.wait().expect("whole wav export succeeds").clone();
        assert_eq!(report.audio.expect("audio report").frames, 4 * 48_000);
        let probed = report.output.expect("ffprobe summary");
        assert!(
            (probed.duration - 4.0).abs() < 0.05,
            "whole-timeline export was {} s",
            probed.duration
        );

        let ranged = dir.join("ranged.wav");
        let job = editor
            .start_wav_export(
                ranged.clone(),
                ComposedExportOptions {
                    range: Some((1.0, 2.0)),
                    ..ComposedExportOptions::default()
                },
            )
            .expect("start ranged wav export");
        let report = job.wait().expect("ranged wav export succeeds").clone();
        assert_eq!(report.audio.expect("audio report").frames, 48_000);
        let probed = report.output.expect("ffprobe summary");
        assert!(
            (probed.duration - 1.0).abs() < 0.05,
            "range_only export was {} s",
            probed.duration
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

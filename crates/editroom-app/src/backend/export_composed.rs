//! The export sheet's composed export pipeline (app side).
//!
//! `editroom_editor::Editor::start_export_with` plans through
//! `editroom_export::plan_with`, which refuses effects (grades, transitions,
//! titles, freezes, speed changes). The export sheet must write files where
//! all of those are really rendered, with loudness normalisation, reframing
//! and container choices, so the app composes the two Wave-1 pipelines:
//!
//! 1. `editroom_render::export_composed` renders the whole timeline through
//!    the CPU compositor (grade/LUT, transitions, text, overlays, freezes,
//!    speed ramps, reverse, fades, reframe crop) into a temporary H.264
//!    video-only file (atomic, overwrite-protected, cancellable).
//! 2. `editroom_export::render_audio_wav` mixes the audio tracks (gains,
//!    fade curves, EQ, mute/solo, duck-under, loudness target + true-peak
//!    limiter) straight into a float WAV beside the output, with its interim
//!    mix scratch in the output folder too.
//! 3. `ffmpeg` muxes video + audio into the requested container (mp4, mov,
//!    mkv, or webm via VP9/Opus), applying the in/out range when asked and
//!    the quality bitrate for web re-encodes; the final file is written to a
//!    temporary beside the target and renamed into place only on success.
//!
//! Cancellation kills the running ffmpeg, removes the temporaries and leaves
//! an existing destination untouched.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use editroom_audio::FadeCurve as AudioFadeCurve;
use editroom_export::{
    AudioClipPlan, AudioRenderPlan, AudioTrackPlan, locate_ffmpeg, render_audio_wav,
    render_audio_wav_pcm24,
};
use editroom_project::{ClipKind, FadeCurve, MediaKind, Project, TrackKind};
use editroom_render::{
    Container as RenderContainer, ExportOptions as RenderExportOptions, MediaProvider,
    export_composed, render_spec_from_project,
};

use crate::actions::ExportRequest;

/// What a finished composed export reports.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct ExportSummary {
    pub output: PathBuf,
    pub elapsed: Duration,
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    pub container: String,
    pub audio: bool,
    pub bytes: u64,
    pub encoder: String,
}

impl ExportSummary {
    pub fn message(&self) -> String {
        match self.container.as_str() {
            "wav" => format!(
                "Done in {:.2}s — WAV 48 kHz 24-bit stereo · {} bytes",
                self.elapsed.as_secs_f64(),
                self.bytes
            ),
            "fcpxml" => format!(
                "Done in {:.2}s — FCPXML 1.10 · {} bytes",
                self.elapsed.as_secs_f64(),
                self.bytes
            ),
            _ => format!(
                "Done in {:.2}s — {}×{} {} · {} frame(s) · {} · {} bytes{}",
                self.elapsed.as_secs_f64(),
                self.width,
                self.height,
                self.container,
                self.frames,
                self.encoder,
                self.bytes,
                if self.audio { " · audio" } else { "" }
            ),
        }
    }
}

struct ExportState {
    output: PathBuf,
    progress: AtomicU32,
    cancel: AtomicBool,
    result: OnceLock<Result<ExportSummary, String>>,
    done: Mutex<()>,
    done_cv: Condvar,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// A composed export in flight (or finished): cheap to clone.
#[derive(Clone)]
pub struct ComposedExportJob {
    state: Arc<ExportState>,
}

impl ComposedExportJob {
    pub fn output(&self) -> &Path {
        &self.state.output
    }

    /// 0…1, monotonic.
    pub fn progress(&self) -> f64 {
        f64::from(self.state.progress.load(Ordering::SeqCst)) / 1000.0
    }

    pub fn is_finished(&self) -> bool {
        self.state.result.get().is_some()
    }

    pub fn result(&self) -> Option<&Result<ExportSummary, String>> {
        self.state.result.get()
    }

    pub fn cancel(&self) {
        self.state.cancel.store(true, Ordering::SeqCst);
    }

    #[allow(dead_code)]
    pub fn is_cancelled(&self) -> bool {
        self.state.cancel.load(Ordering::SeqCst)
    }

    /// Blocks until the export finishes.
    #[allow(dead_code)]
    pub fn wait(&self) -> Result<&ExportSummary, &str> {
        let mut done = match self.state.done.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        while self.state.result.get().is_none() {
            done = match self.state.done_cv.wait(done) {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        match self.state.result.get() {
            Some(Ok(summary)) => Ok(summary),
            Some(Err(error)) => Err(error.as_str()),
            None => Err("export produced no result"),
        }
    }

    /// Cancels if still running and joins within `budget`.
    pub fn shutdown(&self, budget: Duration) {
        if !self.is_finished() {
            self.cancel();
        }
        let handle = self
            .state
            .thread
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        let Some(handle) = handle else { return };
        let deadline = Instant::now() + budget;
        while !handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if handle.is_finished() {
            let _ = handle.join();
        } else {
            eprintln!(
                "editroom-app: the composed export is still stopping; its thread exits once ffmpeg is reaped"
            );
        }
    }
}

/// Starts a composed export for `project` (a snapshot taken on the UI thread)
/// on a thread of its own.
#[allow(clippy::too_many_arguments)]
pub fn start(
    project: Project,
    project_path: Option<PathBuf>,
    request: ExportRequest,
    caption_blocks: Vec<editroom_project::CaptionBlock>,
) -> Result<ComposedExportJob, String> {
    if request.output.as_os_str().is_empty() {
        return Err("the export needs an output path".into());
    }
    if request.output.exists() && !request.overwrite {
        return Err(format!(
            "{} already exists (confirm replace to overwrite it)",
            request.output.display()
        ));
    }
    // Never write over the project file or a source asset.
    let absolute_output = std::path::absolute(&request.output).unwrap_or(request.output.clone());
    if let Some(protected) = &project_path
        && std::path::absolute(protected).ok().as_deref() == Some(absolute_output.as_path())
    {
        return Err(format!(
            "refusing to export over the project file {}",
            protected.display()
        ));
    }
    for asset in &project.assets {
        if let Ok(path) = std::path::absolute(asset.url())
            && path == absolute_output
        {
            return Err(format!(
                "refusing to export over the source media {}",
                asset.url()
            ));
        }
    }
    // The export sheet's own checks (ExportSheet.swift start()): a WAV is
    // the sound, so there must be some; an FCPXML timeline needs clips.
    match request.format.as_str() {
        "video" => {}
        "wav" => {
            if !project
                .clips
                .iter()
                .any(|clip| clip.kind == ClipKind::Audio)
            {
                return Err("there's no audio on the timeline".into());
            }
        }
        "fcpxml" => {
            if project.clips.is_empty() {
                return Err("there's nothing on the timeline".into());
            }
        }
        other => return Err(format!("unknown export format {other:?}")),
    }
    let state = Arc::new(ExportState {
        output: request.output.clone(),
        progress: AtomicU32::new(0),
        cancel: AtomicBool::new(false),
        result: OnceLock::new(),
        done: Mutex::new(()),
        done_cv: Condvar::new(),
        thread: Mutex::new(None),
    });
    let job_state = state.clone();
    let handle = std::thread::Builder::new()
        .name("editroom-composed-export".into())
        .spawn(move || {
            let outcome = run_export(project, project_path, request, caption_blocks, &job_state);
            let _ = job_state.result.set(outcome);
            let _guard = job_state.done.lock();
            job_state.done_cv.notify_all();
        })
        .map_err(|error| format!("cannot start the export thread: {error}"))?;
    if let Ok(mut guard) = state.thread.lock() {
        *guard = Some(handle);
    }
    Ok(ComposedExportJob { state })
}

fn set_progress(state: &ExportState, milli: u32) {
    let value = milli.min(1000);
    let current = state.progress.load(Ordering::SeqCst);
    if value > current {
        state.progress.store(value, Ordering::SeqCst);
    }
}

/// Removes the files given when dropped (success or failure).
struct TempFiles(Vec<PathBuf>);

impl Drop for TempFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn scratch_path(output: &Path, tag: &str, extension: &str) -> PathBuf {
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".into());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    parent.join(format!(
        ".{stem}.{tag}.{}-{stamp}.{extension}",
        std::process::id()
    ))
}

fn run_export(
    project: Project,
    project_path: Option<PathBuf>,
    request: ExportRequest,
    caption_blocks: Vec<editroom_project::CaptionBlock>,
    state: &ExportState,
) -> Result<ExportSummary, String> {
    let started = Instant::now();
    let cancel = &state.cancel;
    if cancel.load(Ordering::SeqCst) {
        return Err("export cancelled".into());
    }
    let duration = project.duration();
    if !(duration.is_finite() && duration > 0.0) {
        return Err("the timeline is empty: nothing to export".into());
    }
    match request.format.as_str() {
        "wav" => return run_wav_export(project, request, state, started),
        "fcpxml" => return run_fcpxml_export(project, request, state, started),
        _ => {}
    }
    let ffmpeg = locate_ffmpeg()
        .ok_or_else(|| "ffmpeg not found (looked next to this program, /opt/homebrew/bin, /usr/local/bin, /usr/bin)".to_string())?;

    // Export range: in/out points when range_only is on.
    let (range_start, range_end) = export_range(&project, request.range_only)?;
    let range_len = range_end - range_start;

    // Output size from the shape options.
    let (out_w, out_h) = output_size(&project, &request);
    let mut spec = export_spec(&project, caption_blocks)?;
    // Reframing is the compositor's cover-canvas crop (the original
    // CompositionBuilder geometry): keep the project-sized spec and ask for
    // the output window, rather than swapping the canvas and filling. The
    // window's centre is the export sheet's crop centre (`request.reframe`,
    // the original `ExportSettings.reframe`); a non-finite value falls back
    // to the middle and the compositor clamps the window inside the picture.
    let (center_x, center_y) = match request.reframe {
        (x, y) if x.is_finite() && y.is_finite() => (x, y),
        _ => (0.5, 0.5),
    };
    spec.reframe = Some(editroom_render::ReframeOutput {
        width: out_w,
        height: out_h,
        center_x,
        center_y,
    });
    for note in editroom_render::probe_source_colors(&mut spec, &ffmpeg) {
        eprintln!("editroom-app: export source colour: {note}");
    }

    let output = state.output.clone();
    ensure_output_parent(&output)?;

    let temp_video = scratch_path(&output, "video", "mp4");
    let temp_audio = scratch_path(&output, "audio", "wav");
    let temp_final = scratch_path(&output, "final", &request.container);
    let temps = TempFiles(vec![
        temp_video.clone(),
        temp_audio.clone(),
        temp_final.clone(),
    ]);

    // 1. Composed video (no audio).
    let mut protected = vec![output.clone()];
    if let Some(path) = &project_path {
        protected.push(path.clone());
    }
    // An in/out range renders only the requested span: composing the whole
    // timeline and trimming in the mux step rendered ~4× more 1080x1920
    // frames than the export contains (the e2e range export took over the
    // 180 s script budget on a busy machine, issue 25). The compositor
    // starts at `range_start`, and the audio mix and mux below use the same
    // range, so the temporary video already begins at 0 s.
    let render_range = composed_render_range(request.range_only, range_start, range_end);
    let render_options = RenderExportOptions {
        ffmpeg: Some(ffmpeg.clone()),
        encoder: None,
        audio_encoder: None,
        container: RenderContainer::Mp4,
        audio: None,
        range: render_range,
        reframe: None,
        overwrite: true,
        protected_paths: protected,
    };
    let mut provider = MediaProvider::with_reverse_config(
        Some(ffmpeg.clone()),
        editroom_render::ReverseBufferConfig::with_external_spill_dir(
            editroom_render::DEFAULT_REVERSE_MEMORY_BYTES,
        ),
    );
    let mut on_progress = |p: editroom_render::ExportProgress| {
        if p.total_frames > 0 {
            let milli = ((p.frame as f64 / p.total_frames as f64) * 700.0) as u32;
            set_progress(state, milli);
        }
    };
    let report = export_composed(
        &spec,
        &mut provider,
        &temp_video,
        &render_options,
        &mut on_progress,
        cancel,
    )
    .map_err(|error| match error {
        editroom_render::RenderError::Cancelled => "export cancelled".to_string(),
        other => format!("video compose failed: {other}"),
    })?;
    if cancel.load(Ordering::SeqCst) {
        return Err("export cancelled".into());
    }
    set_progress(state, 720);

    // 2. Audio mix (DSP: gains, fades, EQ, mute/solo, duck, loudness, true peak).
    let has_audio_clips = project
        .clips
        .iter()
        .any(|clip| clip.kind == ClipKind::Audio && clip.asset_id.is_some());
    let mut audio_written = false;
    if request.include_audio && has_audio_clips {
        let plan = audio_plan(&project, range_start, range_end, &request)?;
        // Stream the mix straight into the temporary WAV beside the output
        // (never collected into one Vec: a long timeline's mix does not fit
        // in memory), with the interim mix's scratch file in the output
        // folder too (never the system temp dir). The temporary is removed
        // on failure or cancellation by `temps`.
        render_audio_wav(
            &plan,
            cancel,
            &temp_audio,
            output.parent(),
            &mut |fraction| {
                let milli = 720 + (fraction.clamp(0.0, 1.0) * 60.0) as u32;
                set_progress(state, milli);
            },
        )
        .map_err(|error| match error {
            editroom_export::ExportError::Cancelled => "export cancelled".to_string(),
            other => format!("audio mix failed: {other}"),
        })?;
        audio_written = true;
    }
    if cancel.load(Ordering::SeqCst) {
        return Err("export cancelled".into());
    }
    set_progress(state, 780);

    // 3. Mux / re-encode into the requested container.
    let container = request.container.as_str();
    let web_quality = request.quality == "web";
    mux(
        &ffmpeg,
        &temp_video,
        audio_written.then_some(temp_audio.as_path()),
        &temp_final,
        container,
        range_len,
        request.range_only,
        web_quality,
        out_w,
        out_h,
        spec.fps,
        cancel,
    )?;
    if cancel.load(Ordering::SeqCst) {
        return Err("export cancelled".into());
    }
    set_progress(state, 950);

    // Atomic install: rename over the destination (confirmed above).
    std::fs::rename(&temp_final, &output)
        .map_err(|error| format!("cannot install {}: {error}", output.display()))?;
    // The final file has been renamed into place, so its temp path no
    // longer exists and the guard's cleanup cannot touch the output.
    drop(temps);
    set_progress(state, 1000);
    let bytes = std::fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
    let summary = ExportSummary {
        output,
        elapsed: started.elapsed(),
        frames: report.frames,
        width: report.width,
        height: report.height,
        container: container.to_string(),
        audio: audio_written,
        bytes,
        encoder: report.encoder,
    };
    Ok(summary)
}

/// The range handed to the compositor: the in/out range when the range
/// option is on (the compositor renders only those timeline frames), else
/// `None` for the whole timeline.
fn composed_render_range(range_only: bool, range_start: f64, range_end: f64) -> Option<(f64, f64)> {
    range_only.then_some((range_start, range_end))
}

/// The export range in timeline seconds: the in/out points when `range_only`
/// is on, the whole timeline otherwise.
fn export_range(project: &Project, range_only: bool) -> Result<(f64, f64), String> {
    let duration = project.duration();
    let (range_start, range_end) = if range_only {
        let a = project.in_point.unwrap_or(0.0).clamp(0.0, duration);
        let b = project.out_point.unwrap_or(duration).clamp(a, duration);
        (a, b)
    } else {
        (0.0, duration)
    };
    if !(range_end - range_start).is_finite() || range_end - range_start <= 0.0 {
        return Err("the export range is empty".into());
    }
    Ok((range_start, range_end))
}

fn ensure_output_parent(output: &Path) -> Result<(), String> {
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        return Err(format!(
            "the output folder {} does not exist",
            parent.display()
        ));
    }
    Ok(())
}

/// WAV Audio export: the DSP mix streamed straight into a 48 kHz 24-bit
/// stereo PCM WAV (the original WAV format), with the in/out range, loudness
/// target and true-peak ceiling (WAV's own ceiling: −1.1 dBTP). Writes to a
/// temporary beside the target and renames it into place on success; a
/// cancelled or failed render leaves the destination untouched.
fn run_wav_export(
    project: Project,
    request: ExportRequest,
    state: &ExportState,
    started: Instant,
) -> Result<ExportSummary, String> {
    let cancel = &state.cancel;
    let (range_start, range_end) = export_range(&project, request.range_only)?;
    let output = state.output.clone();
    ensure_output_parent(&output)?;
    let plan = audio_plan(&project, range_start, range_end, &request)?;
    let temp = scratch_path(&output, "audio", "wav");
    let temps = TempFiles(vec![temp.clone()]);
    let report = render_audio_wav_pcm24(&plan, cancel, &temp, output.parent(), &mut |fraction| {
        let milli = (fraction.clamp(0.0, 1.0) * 950.0) as u32;
        set_progress(state, milli);
    })
    .map_err(|error| match error {
        editroom_export::ExportError::Cancelled => "export cancelled".to_string(),
        other => format!("audio mix failed: {other}"),
    })?;
    if cancel.load(Ordering::SeqCst) {
        return Err("export cancelled".into());
    }
    std::fs::rename(&temp, &output)
        .map_err(|error| format!("cannot install {}: {error}", output.display()))?;
    drop(temps);
    set_progress(state, 1000);
    let bytes = std::fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
    Ok(ExportSummary {
        output,
        elapsed: started.elapsed(),
        frames: report.frames as u64,
        width: 0,
        height: 0,
        container: "wav".to_string(),
        audio: true,
        bytes,
        encoder: editroom_export::AUDIO_MIX_ENCODER.to_string(),
    })
}

/// FCPXML Timeline export: the project's timeline as FCPXML 1.10 (the
/// original `FCPXMLExporter`, referencing the source media on disk). The
/// in/out range is cropped into the project first; the event/project name is
/// the output file's stem.
fn run_fcpxml_export(
    project: Project,
    request: ExportRequest,
    state: &ExportState,
    started: Instant,
) -> Result<ExportSummary, String> {
    if project.clips.is_empty() {
        return Err("there's nothing on the timeline".into());
    }
    let (range_start, range_end) = export_range(&project, request.range_only)?;
    let export_project = if request.range_only {
        project.cropped((range_start, range_end))
    } else {
        project
    };
    let output = state.output.clone();
    ensure_output_parent(&output)?;
    let title = output
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    if state.cancel.load(Ordering::SeqCst) {
        return Err("export cancelled".into());
    }
    editroom_project::fcpxml::export_fcpxml(&export_project, &title, &output)
        .map_err(|error| format!("cannot write {}: {error}", output.display()))?;
    set_progress(state, 1000);
    let bytes = std::fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
    Ok(ExportSummary {
        output,
        elapsed: started.elapsed(),
        frames: 0,
        width: export_project.width,
        height: export_project.height,
        container: "fcpxml".to_string(),
        audio: false,
        bytes,
        encoder: "FCPXML 1.10".to_string(),
    })
}

fn output_size(project: &Project, request: &ExportRequest) -> (u32, u32) {
    // One implementation of the shape/aspect math, shared with the export
    // sheet's crop preview (`ExportRequest::output_size`).
    request.output_size(project.width, project.height)
}

/// The render spec for an export: the project's layers and timing plus the
/// caption overlay from the blocks laid out at export start (the overlay
/// respects the track's hidden flag and carries its style into the
/// compositor; no track/blocks leaves the spec caption-free).
fn export_spec(
    project: &Project,
    caption_blocks: Vec<editroom_project::CaptionBlock>,
) -> Result<editroom_render::RenderSpec, String> {
    let mut spec = render_spec_from_project(project).map_err(|e| e.to_string())?;
    spec.captions = editroom_render::caption_overlay(project, caption_blocks);
    Ok(spec)
}

fn map_curve(c: Option<FadeCurve>) -> AudioFadeCurve {
    match c.unwrap_or_default() {
        FadeCurve::Linear => AudioFadeCurve::Linear,
        FadeCurve::EaseIn => AudioFadeCurve::EaseIn,
        FadeCurve::EaseOut => AudioFadeCurve::EaseOut,
        FadeCurve::Smooth => AudioFadeCurve::Smooth,
    }
}

fn audio_plan(
    project: &Project,
    range_start: f64,
    range_end: f64,
    request: &ExportRequest,
) -> Result<AudioRenderPlan, String> {
    use editroom_audio::Equalizer as AudioEq;
    let mut tracks: Vec<AudioTrackPlan> = Vec::new();
    for track in &project.audio_tracks {
        if track.kind != TrackKind::Audio {
            continue;
        }
        let mut clips: Vec<AudioClipPlan> = Vec::new();
        for clip in project
            .clips
            .iter()
            .filter(|clip| clip.track_id == track.id && clip.kind == ClipKind::Audio)
        {
            let Some(asset) = clip.asset_id.and_then(|id| project.asset(id)) else {
                continue;
            };
            if asset.kind == MediaKind::Audio && asset.url().is_empty() {
                continue;
            }
            let seg_start = clip.start.max(range_start);
            let seg_end = clip.end().min(range_end);
            if seg_end - seg_start <= 1e-9 {
                continue;
            }
            let source_start = clip.source_start + (seg_start - clip.start) * clip.speed.max(0.0);
            let eq = clip.eq.as_ref().filter(|e| e.on).map(|e| AudioEq {
                on: true,
                cut_rumble: e.cut_rumble,
                bass: e.bass,
                mid: e.mid,
                treble: e.treble,
            });
            let voice = clip
                .voice_isolation
                .as_ref()
                .filter(|v| v.on)
                .map(|v| v.amount);
            clips.push(AudioClipPlan {
                path: asset.url().to_string(),
                timeline_start: seg_start - range_start,
                duration: seg_end - seg_start,
                clip_start: clip.start - range_start,
                clip_duration: clip.duration,
                source_start,
                speed: clip.speed,
                gain_db: clip.gain_db,
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
                fade_in_curve: map_curve(clip.fade_in_curve),
                fade_out_curve: map_curve(clip.fade_out_curve),
                eq,
                voice_isolation: voice,
            });
        }
        // Duck-under: map the track id to its index in this plan.
        let duck_under = track.duck_under.and_then(|under| {
            project
                .audio_tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio)
                .position(|t| t.id == under)
        });
        tracks.push(AudioTrackPlan {
            gain_db: track.gain_db,
            muted: track.muted,
            solo: track.solo,
            duck_under,
            duck_db: track.duck_db,
            clips,
        });
    }
    // An explicit true-peak ceiling engages the limiter even with "As mixed"
    // (no loudness target); an active EQ / voice isolation can lift peaks so
    // those always engage it too. The format's own ceiling is the original
    // `Exporter.ceiling`: −1.1 dBTP for WAV, −1.5 dBTP for video.
    let any_eq = project.clips.iter().any(|c| {
        c.eq.as_ref().is_some_and(|e| e.on) || c.voice_isolation.as_ref().is_some_and(|v| v.on)
    });
    let default_ceiling = if request.format == "wav" { -1.1 } else { -1.5 };
    Ok(AudioRenderPlan {
        sample_rate: 48_000,
        channels: 2,
        total: range_end - range_start,
        target_lufs: request.loudness,
        true_peak_db: request.true_peak.unwrap_or(default_ceiling),
        force_limit: request.true_peak.is_some() || any_eq,
        tracks,
    })
}

#[allow(clippy::too_many_arguments)]
fn mux(
    ffmpeg: &Path,
    video: &Path,
    audio: Option<&Path>,
    output: &Path,
    container: &str,
    range_len: f64,
    reencode_range: bool,
    web_quality: bool,
    out_w: u32,
    out_h: u32,
    fps: f64,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let available = editroom_render::available_encoders(ffmpeg).unwrap_or_default();
    let args = build_mux_args(
        video,
        audio,
        output,
        container,
        range_len,
        reencode_range,
        web_quality,
        out_w,
        out_h,
        fps,
        &available,
    )?;
    run_ffmpeg(ffmpeg, &args, cancel)
}

/// Picks the H.264 encoder for a re-encode: LGPL OpenH264 first, then
/// VideoToolbox, then the user's ffmpeg's libx264 fallback.
fn choose_h264_encoder(available: &[String]) -> Option<&'static str> {
    ["libopenh264", "h264_videotoolbox", "libx264"]
        .into_iter()
        .find(|name| available.iter().any(|e| e == name))
}

fn h264_encoder_args(encoder: &str, bitrate: u64) -> Vec<String> {
    if encoder == "libx264" {
        vec![
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "medium".into(),
            "-b:v".into(),
            format!("{bitrate}"),
            "-pix_fmt".into(),
            "yuv420p".into(),
        ]
    } else {
        vec![
            "-c:v".into(),
            encoder.into(),
            "-b:v".into(),
            format!("{bitrate}"),
            "-pix_fmt".into(),
            "yuv420p".into(),
        ]
    }
}

/// Builds the final mux/encode argument list. Pure over `available` encoders
/// so the range/quality container choices are unit-testable.
///
/// The composed video (and the mixed audio) already cover exactly the
/// requested range, so there is no input seek here: `-t range_len` trims
/// the output. An in/out range with an H.264 container still re-encodes
/// (rather than stream-copying) so the range's edges are exact.
#[allow(clippy::too_many_arguments)]
fn build_mux_args(
    video: &Path,
    audio: Option<&Path>,
    output: &Path,
    container: &str,
    range_len: f64,
    reencode_range: bool,
    web_quality: bool,
    out_w: u32,
    out_h: u32,
    fps: f64,
    available: &[String],
) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
    ];
    args.push("-i".into());
    args.push(video.display().to_string());
    if let Some(audio) = audio {
        args.push("-i".into());
        args.push(audio.display().to_string());
    }
    let bpp = if web_quality { 0.085 } else { 0.2 };
    let bitrate = (f64::from(out_w) * f64::from(out_h) * fps.min(60.0) * bpp) as u64;
    let reencode = web_quality || reencode_range;
    let h264 = || -> Result<Option<&'static str>, String> {
        if !reencode {
            return Ok(None);
        }
        choose_h264_encoder(available)
            .map(Some)
            .ok_or_else(|| {
                "no H.264 encoder (libopenh264/h264_videotoolbox/libx264) is available in ffmpeg for the re-encode".to_string()
            })
    };
    match container {
        "webm" => {
            let vp9 = available.iter().any(|e| e == "libvpx-vp9");
            if vp9 {
                args.extend([
                    "-c:v".into(),
                    "libvpx-vp9".into(),
                    "-b:v".into(),
                    format!("{bitrate}"),
                    "-deadline".into(),
                    "realtime".into(),
                    "-cpu-used".into(),
                    "4".into(),
                ]);
            } else {
                args.extend([
                    "-c:v".into(),
                    "libvpx".into(),
                    "-b:v".into(),
                    format!("{bitrate}"),
                ]);
            }
            if audio.is_some() {
                args.extend([
                    "-c:a".into(),
                    "libopus".into(),
                    "-b:a".into(),
                    "160k".into(),
                ]);
            }
            args.extend([
                "-t".into(),
                format!("{range_len:.6}"),
                "-f".into(),
                "webm".into(),
            ]);
        }
        "mkv" => {
            match h264()? {
                Some(enc) => args.extend(h264_encoder_args(enc, bitrate)),
                None => args.extend(["-c:v".into(), "copy".into()]),
            }
            args.extend(["-t".into(), format!("{range_len:.6}")]);
            if audio.is_some() {
                args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
            }
            args.extend(["-f".into(), "matroska".into()]);
        }
        "mov" => {
            match h264()? {
                Some(enc) => args.extend(h264_encoder_args(enc, bitrate)),
                None => args.extend(["-c:v".into(), "copy".into()]),
            }
            if audio.is_some() {
                args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
            }
            args.extend([
                "-t".into(),
                format!("{range_len:.6}"),
                "-movflags".into(),
                "+faststart".into(),
                "-f".into(),
                "mov".into(),
            ]);
        }
        _ => {
            match h264()? {
                Some(enc) => args.extend(h264_encoder_args(enc, bitrate)),
                None => args.extend(["-c:v".into(), "copy".into()]),
            }
            if audio.is_some() {
                args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
            }
            args.extend([
                "-t".into(),
                format!("{range_len:.6}"),
                "-movflags".into(),
                "+faststart".into(),
                "-f".into(),
                "mp4".into(),
            ]);
        }
    }
    args.push(output.display().to_string());
    Ok(args)
}

fn run_ffmpeg(ffmpeg: &Path, args: &[String], cancel: &AtomicBool) -> Result<(), String> {
    let mut child: Child = Command::new(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", ffmpeg.display()))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr {
            use std::io::Read;
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return Err("export cancelled".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(format!("waiting for ffmpeg: {error}"));
            }
        }
    };
    let bytes = reader.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "ffmpeg mux failed ({}): {}",
            status,
            String::from_utf8_lossy(&bytes).trim()
        ))
    }
}

/// Renders a single composed frame for tests/scripts (no file written):
/// useful to verify the preview path.
#[allow(dead_code)]
pub fn render_single(project: &Project, t: f64) -> Result<editroom_render::Frame, String> {
    let spec = render_spec_from_project(project).map_err(|e| e.to_string())?;
    let mut compositor = editroom_render::Compositor::new(spec).map_err(|e| e.to_string())?;
    let mut provider = MediaProvider::new(None);
    compositor
        .render_frame(t, &mut provider)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_spec_carries_the_captions_unless_hidden_or_empty() {
        use editroom_project::captions::{CaptionBlock, CaptionStyle, CaptionTrack, CaptionWord};
        let mut project = Project::new(320, 180, 30.0);
        let block = CaptionBlock {
            clip_id: editroom_project::ClipId::new_v4(),
            asset_id: editroom_project::AssetId::new_v4(),
            start: 0.0,
            end: 1.0,
            words: vec![CaptionWord {
                start: 0.0,
                end: 1.0,
                text: "Hi".into(),
                source: 0.0,
                covers: vec![0.0],
            }],
        };
        // No caption track: the spec has no captions (unchanged export).
        assert!(
            export_spec(&project, vec![block.clone()])
                .expect("spec")
                .captions
                .is_none()
        );
        project.captions = Some(CaptionTrack {
            hidden: false,
            style: CaptionStyle {
                size: 88.0,
                ..CaptionStyle::default()
            },
            other: Default::default(),
        });
        // Empty blocks draw nothing.
        assert!(
            export_spec(&project, Vec::new())
                .expect("spec")
                .captions
                .is_none()
        );
        let spec = export_spec(&project, vec![block.clone()]).expect("spec");
        let captions = spec.captions.expect("captions carried");
        assert_eq!(captions.style.size, 88.0);
        assert_eq!(captions.blocks.len(), 1);
        // A hidden track exports no captions.
        project.captions.as_mut().unwrap().hidden = true;
        assert!(
            export_spec(&project, vec![block])
                .expect("spec")
                .captions
                .is_none()
        );
    }

    #[test]
    fn output_sizes_follow_the_shape_options() {
        let project = Project::new(1920, 1080, 30.0);
        let mut req = ExportRequest::default();
        assert_eq!(output_size(&project, &req), (1920, 1080));
        req.shape = "vertical".into();
        assert_eq!(output_size(&project, &req), (1080, 1920));
        req.shape = "square".into();
        assert_eq!(output_size(&project, &req), (1080, 1080));
        req.shape = "original".into();
        req.height = Some(720);
        assert_eq!(output_size(&project, &req), (1280, 720));
        req.shape = "custom".into();
        req.height = None;
        req.custom = Some((640, 480));
        assert_eq!(output_size(&project, &req), (640, 480));
        // Custom aspect scaled to a chosen height keeps 4:3 → 960x720.
        req.height = Some(720);
        assert_eq!(output_size(&project, &req), (960, 720));
        req.custom = Some((1080, 1920));
        req.height = Some(1080);
        assert_eq!(output_size(&project, &req), (608, 1080));
    }

    #[test]
    fn the_reframe_centre_comes_from_the_request_and_clamps_like_the_compositor() {
        // The export request's centre is what the compositor sees: different
        // centres keep different windows of the cover canvas (9:16 out of
        // 16:9: canvas 3413x1920, window 1080x1920).
        use editroom_render::{ReframeOutput, cover_canvas};
        let req = ExportRequest {
            shape: "vertical".into(),
            reframe: (0.3, 0.5),
            ..Default::default()
        };
        let (w, h) = req.output_size(1920, 1080);
        assert_eq!((w, h), (1080, 1920));
        let centre = |req: &ExportRequest| -> (f64, f64) {
            match req.reframe {
                (x, y) if x.is_finite() && y.is_finite() => (x, y),
                _ => (0.5, 0.5),
            }
        };
        let (cx, cy) = centre(&req);
        let left = cover_canvas(1920, 1080, w, h, cx, cy);
        let mid = cover_canvas(1920, 1080, w, h, 0.5, 0.5);
        assert_eq!(left.0, 3413);
        assert_ne!(left.2, mid.2, "a different centre crops a different window");
        assert!(left.2 < mid.2, "0.3 sits left of the middle");
        // Out-of-range centres clamp to the edges; non-finite falls back to
        // the middle before reaching the compositor.
        assert_eq!(cover_canvas(1920, 1080, w, h, 0.0, 0.5).2, 0);
        assert_eq!(cover_canvas(1920, 1080, w, h, 1.0, 0.5).2, 3413 - 1080);
        let bad = ExportRequest {
            reframe: (f64::NAN, f64::INFINITY),
            ..Default::default()
        };
        assert_eq!(centre(&bad), (0.5, 0.5));
        // The compositor spec built from the same request carries the centre.
        let output = ReframeOutput {
            width: w,
            height: h,
            center_x: cx,
            center_y: cy,
        };
        assert_eq!(output.center_x, 0.3);
    }

    fn audio_fixture(eq: bool) -> (Project, editroom_project::AssetId, editroom_project::ClipId) {
        use editroom_project::{Clip, Equalizer, MediaAsset, MediaKind};
        let mut project = Project::new(1920, 1080, 30.0);
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(MediaAsset {
            id: asset_id,
            path: "/media/tone.wav".into(),
            relative_path: None,
            playable_path: None,
            name: "tone".into(),
            kind: MediaKind::Audio,
            duration: 4.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let track = project.audio_tracks[0].id;
        let clip_id = editroom_project::Marker::new(0.0, "").id;
        project.clips.push(Clip {
            id: clip_id,
            track_id: track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 1.0,
            duration: 3.0,
            source_start: 0.5,
            eq: eq.then(|| Equalizer::new(3.0, 0.0, 0.0, false)),
            ..Clip::default()
        });
        (project, asset_id, clip_id)
    }

    #[test]
    fn audio_plan_applies_range_clips_and_true_peak_limits() {
        let (project, asset, _clip) = audio_fixture(true);
        let mut req = ExportRequest {
            loudness: Some(-14.0),
            ..Default::default()
        };
        let plan = audio_plan(&project, 1.5, 3.0, &req).expect("plan");
        assert!((plan.total - 1.5).abs() < 1e-9);
        assert_eq!(plan.target_lufs, Some(-14.0));
        // The range cuts the head: source_start advances by the cut, the clip
        // starts at output 0 and retains its original clip_start for fades.
        let clips = &plan.tracks[0].clips;
        assert_eq!(clips.len(), 1);
        assert!((clips[0].timeline_start - 0.0).abs() < 1e-9);
        assert!((clips[0].duration - 1.5).abs() < 1e-9);
        assert!((clips[0].source_start - 1.0).abs() < 1e-9);
        assert!((clips[0].clip_start - (-0.5)).abs() < 1e-9);
        assert_eq!(clips[0].path, "/media/tone.wav");
        // An active EQ forces the limiter even without an explicit ceiling.
        assert!(plan.force_limit);
        // Explicit true peak forces it with "As mixed" (no loudness target).
        let (project, _, _) = audio_fixture(false);
        req.loudness = None;
        let plan = audio_plan(&project, 0.0, 4.0, &req).expect("plan");
        assert!(!plan.force_limit);
        assert_eq!(plan.true_peak_db, -1.5);
        req.true_peak = Some(-1.0);
        let plan = audio_plan(&project, 0.0, 4.0, &req).expect("plan");
        assert!(plan.force_limit);
        assert_eq!(plan.true_peak_db, -1.0);
        // WAV's own ceiling is -1.1 dBTP (the original Exporter.ceiling);
        // an explicit true peak still wins.
        req.format = "wav".into();
        req.true_peak = None;
        let plan = audio_plan(&project, 0.0, 4.0, &req).expect("plan");
        assert_eq!(plan.true_peak_db, -1.1);
        req.true_peak = Some(-2.0);
        let plan = audio_plan(&project, 0.0, 4.0, &req).expect("wav plan");
        assert_eq!(plan.true_peak_db, -2.0);
        let _ = (asset, _clip);
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-app-tests"));
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = base
            .join("editroom-app-tests")
            .join(format!("{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn write_pcm16_mono_wav(path: &Path, seconds: f64) {
        let rate = 48_000u32;
        let frames = (seconds * f64::from(rate)) as usize;
        let mut data = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / f64::from(rate);
            let v = (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.5;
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

    #[test]
    fn export_format_checks_and_fcpxml_output() {
        let dir = scratch_dir("export-formats-fcpxml");
        let project = Project::new(1920, 1080, 30.0);
        // A WAV needs sound; an FCPXML needs clips; unknown formats are
        // refused before a job starts.
        let wav_req = ExportRequest {
            output: dir.join("out.wav"),
            format: "wav".into(),
            ..Default::default()
        };
        let error = match start(project.clone(), None, wav_req, Vec::new()) {
            Ok(_) => panic!("WAV without audio must be refused"),
            Err(error) => error,
        };
        assert!(error.contains("no audio"), "{error}");
        let xml_req = ExportRequest {
            output: dir.join("out.fcpxml"),
            format: "fcpxml".into(),
            ..Default::default()
        };
        let error = match start(project.clone(), None, xml_req, Vec::new()) {
            Ok(_) => panic!("FCPXML of an empty timeline must be refused"),
            Err(error) => error,
        };
        assert!(error.contains("nothing on the timeline"), "{error}");
        let unknown = ExportRequest {
            output: dir.join("out.bin"),
            format: "bmp".into(),
            ..Default::default()
        };
        assert!(start(project.clone(), None, unknown, Vec::new()).is_err());

        let mut project = project;
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(editroom_project::MediaAsset {
            id: asset_id,
            path: "/nonexistent/editroom-app-tests/clip.mov".into(),
            relative_path: None,
            playable_path: None,
            name: "clip".into(),
            kind: MediaKind::Video,
            duration: 4.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let track = project.video_tracks[0].id;
        project.clips.push(editroom_project::Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: track,
            kind: ClipKind::Video,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 4.0,
            ..Default::default()
        });
        project.in_point = Some(1.0);
        project.out_point = Some(3.0);
        let output = dir.join("Cut.fcpxml");
        let xml_req = ExportRequest {
            output: output.clone(),
            format: "fcpxml".into(),
            range_only: true,
            ..Default::default()
        };
        let job = start(project, None, xml_req, Vec::new()).expect("start fcpxml export");
        let summary = job.wait().expect("fcpxml export succeeds").clone();
        assert_eq!(summary.container, "fcpxml");
        assert!(
            summary.message().contains("FCPXML 1.10"),
            "{}",
            summary.message()
        );
        let text = std::fs::read_to_string(&output).expect("read fcpxml");
        assert!(
            text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n")
        );
        // The output file's stem is the event/project title.
        assert!(text.contains("<event name=\"Cut\">"), "{text}");
        assert!(text.contains("<project name=\"Cut\">"));
        assert!(text.contains(
            "<media-rep kind=\"original-media\" src=\"file:///nonexistent/editroom-app-tests/clip.mov\"/>"
        ));
        // Cropped to 1..3 s: 2 s = 60 frames on the original's 1001/30000 s
        // grid = 1001/500 s for both the sequence and the clip.
        assert!(
            text.contains("<sequence format=\"r1\" duration=\"1001/500s\""),
            "{text}"
        );
        // The cropped clip starts at source second 1 (snap(1.0) on the
        // 1001/30000 s grid) and runs for the 2 s range.
        assert!(
            text.contains(
                "<video ref=\"r2\" offset=\"0s\" name=\"clip\" duration=\"1001/500s\" start=\"1001/1000s\" format=\"r1\"/>"
            ),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_export_writes_48k_24bit_stereo_pcm_for_the_range() {
        let dir = scratch_dir("export-formats-wav");
        let source = dir.join("tone.wav");
        write_pcm16_mono_wav(&source, 2.0);
        let mut project = Project::new(1920, 1080, 30.0);
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(editroom_project::MediaAsset {
            id: asset_id,
            path: source.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name: "tone".into(),
            kind: MediaKind::Audio,
            duration: 2.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let track = project.audio_tracks[0].id;
        project.clips.push(editroom_project::Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 2.0,
            ..Default::default()
        });
        project.in_point = Some(0.5);
        project.out_point = Some(1.5);
        let output = dir.join("mix.wav");
        let req = ExportRequest {
            output: output.clone(),
            format: "wav".into(),
            range_only: true,
            loudness: Some(-14.0),
            ..Default::default()
        };
        let job = start(project, None, req, Vec::new()).expect("start wav export");
        let summary = job.wait().expect("wav export succeeds").clone();
        assert_eq!(summary.container, "wav");
        assert!(summary.audio);
        assert!(
            summary.message().contains("WAV 48 kHz 24-bit"),
            "{}",
            summary.message()
        );
        let bytes = std::fs::read(&output).expect("read wav");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1, "PCM");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2, "stereo");
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            48_000
        );
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 24, "24-bit");
        let data_at = bytes
            .windows(4)
            .position(|window| window == b"data")
            .expect("data chunk");
        let data_len = u32::from_le_bytes([
            bytes[data_at + 4],
            bytes[data_at + 5],
            bytes[data_at + 6],
            bytes[data_at + 7],
        ]) as usize;
        assert_eq!(data_len, 48_000 * 6, "one second of 48 kHz 24-bit stereo");
        assert_eq!(bytes.len(), data_at + 8 + data_len);
        // Only the source and the output remain: no temporary left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "tone.wav" && name != "mix.wav")
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_existing_target_is_refused_without_overwrite() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-app-tests"));
        let dir = base.join("editroom-app-tests").join("export-overwrite");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let output = dir.join("existing.mp4");
        std::fs::write(&output, b"old").expect("seed");
        let project = Project::new(1920, 1080, 30.0);
        let req = ExportRequest {
            output: output.clone(),
            ..Default::default()
        };
        let err = match start(project, None, req, Vec::new()) {
            Ok(_) => panic!("must refuse an existing target without overwrite"),
            Err(error) => error,
        };
        assert!(err.contains("already exists"), "{err}");
        // The existing file is untouched.
        assert_eq!(std::fs::read(&output).expect("read"), b"old");
    }

    #[test]
    fn mux_args_reencode_for_a_range_and_copy_for_a_plain_high_export() {
        let available = vec!["libopenh264".to_string(), "h264_videotoolbox".to_string()];
        let video = Path::new("/tmp/v.mp4");
        let audio = Path::new("/tmp/a.wav");
        let out = Path::new("/tmp/out.mp4");
        let plain = build_mux_args(
            video,
            Some(audio),
            out,
            "mp4",
            7.5,
            false,
            false,
            1920,
            1080,
            30.0,
            &available,
        )
        .expect("plain args");
        assert!(plain.windows(2).any(|w| w[0] == "-c:v" && w[1] == "copy"));
        assert!(
            !plain
                .windows(2)
                .any(|w| w[0] == "-c:v" && w[1] == "libopenh264")
        );

        let ranged = build_mux_args(
            video,
            Some(audio),
            out,
            "mp4",
            2.0,
            true,
            false,
            1920,
            1080,
            30.0,
            &available,
        )
        .expect("range args");
        // The composed video already starts at the range start: no input
        // seek, the length comes from -t, and a range still re-encodes
        // instead of stream-copying (exact range edges).
        assert!(
            !ranged.windows(2).any(|w| w[0] == "-ss"),
            "no input seek: the compose step rendered only the range"
        );
        assert!(
            ranged
                .windows(2)
                .any(|w| w[0] == "-t" && w[1] == "2.000000")
        );
        assert!(
            ranged
                .windows(2)
                .any(|w| w[0] == "-c:v" && w[1] == "libopenh264")
        );
        assert!(!ranged.windows(2).any(|w| w[0] == "-c:v" && w[1] == "copy"));

        // Web quality re-encodes too; mkv range also avoids copy.
        let web = build_mux_args(
            video, None, out, "mkv", 7.5, false, true, 1920, 1080, 30.0, &available,
        )
        .expect("web args");
        assert!(
            web.windows(2)
                .any(|w| w[0] == "-c:v" && w[1] == "libopenh264")
        );
        // No H.264 encoder available with a range is a visible error, not a
        // silent approximate copy.
        assert!(
            build_mux_args(
                video,
                None,
                out,
                "mp4",
                2.0,
                true,
                false,
                1920,
                1080,
                30.0,
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn fade_curves_map_to_the_audio_crate_types() {
        assert_eq!(map_curve(None), AudioFadeCurve::Linear);
        assert_eq!(map_curve(Some(FadeCurve::EaseIn)), AudioFadeCurve::EaseIn);
        assert_eq!(map_curve(Some(FadeCurve::Smooth)), AudioFadeCurve::Smooth);
    }

    /// Issue 21: the composed (video container) export streams its audio mix
    /// through `render_audio_wav` into the temporary beside the output, with
    /// the interim mix's scratch in the output folder too, and leaves neither
    /// temporary nor scratch behind. Needs ffmpeg; skipped with a reason
    /// when absent.
    #[test]
    fn composed_export_streams_the_audio_mix_beside_the_output_and_cleans_up() {
        let Some(ffmpeg) = editroom_export::locate_ffmpeg() else {
            eprintln!("skipping: no ffmpeg on this machine");
            return;
        };
        let dir = scratch_dir("composed-audio");
        let source = dir.join("source.mp4");
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x240:rate=30:d=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=1",
                "-filter_complex",
                "[1:a]pan=stereo|c0=c0|c1=c0[a]",
                "-map",
                "0:v",
                "-map",
                "[a]",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "30",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-t",
                "1",
            ])
            .arg(&source)
            .status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("skipping: this ffmpeg cannot generate the fixture");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let mut project = Project::new(320, 240, 30.0);
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(editroom_project::MediaAsset {
            id: asset_id,
            path: source.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name: "source".into(),
            kind: MediaKind::Video,
            duration: 1.0,
            width: 320,
            height: 240,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let video_track = project.video_tracks[0].id;
        project.clips.push(editroom_project::Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: video_track,
            kind: ClipKind::Video,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 1.0,
            ..Default::default()
        });
        let audio_track = project.audio_tracks[0].id;
        project.clips.push(editroom_project::Clip {
            id: editroom_project::Marker::new(1.0, "").id,
            track_id: audio_track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 1.0,
            ..Default::default()
        });
        let output = dir.join("out.mp4");
        let req = ExportRequest {
            output: output.clone(),
            overwrite: true,
            loudness: Some(-14.0),
            ..Default::default()
        };
        let job = start(project, None, req, Vec::new()).expect("start composed export");
        let summary = job.wait().expect("composed export succeeds").clone();
        assert!(summary.audio, "the export includes the mixed audio");
        assert_eq!(summary.container, "mp4");
        assert!(output.is_file() && summary.bytes > 0);
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "source.mp4" && name != "out.mp4")
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue 41 residual (issue 44 item 6): the composed export test above
    /// only uses a 1 s source, which cannot show that a multi-second range
    /// export really renders every frame of the span with its audio. A 4 s
    /// real ffmpeg source (320x240@30 with AAC stereo sound), a project
    /// in/out range of 1..3 s and the real composed-export pipeline must
    /// produce a ~2 s mp4 with video and audio streams.
    #[test]
    fn composed_export_renders_a_multi_second_range_with_audio_and_video() {
        let Some(ffmpeg) = editroom_export::locate_ffmpeg() else {
            eprintln!("skipping: no ffmpeg on this machine");
            return;
        };
        let dir = scratch_dir("composed-range");
        let source = dir.join("source-4s.mp4");
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x240:rate=30:d=4",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=4",
                "-filter_complex",
                "[1:a]pan=stereo|c0=c0|c1=c0[a]",
                "-map",
                "0:v",
                "-map",
                "[a]",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "30",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-t",
                "4",
            ])
            .arg(&source)
            .status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("skipping: this ffmpeg cannot generate the fixture");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let mut project = Project::new(320, 240, 30.0);
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(editroom_project::MediaAsset {
            id: asset_id,
            path: source.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name: "source-4s".into(),
            kind: MediaKind::Video,
            duration: 4.0,
            width: 320,
            height: 240,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let video_track = project.video_tracks[0].id;
        project.clips.push(editroom_project::Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: video_track,
            kind: ClipKind::Video,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 4.0,
            ..Default::default()
        });
        let audio_track = project.audio_tracks[0].id;
        project.clips.push(editroom_project::Clip {
            id: editroom_project::Marker::new(1.0, "").id,
            track_id: audio_track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 4.0,
            ..Default::default()
        });
        project.in_point = Some(1.0);
        project.out_point = Some(3.0);
        let output = dir.join("out-2s.mp4");
        let req = ExportRequest {
            output: output.clone(),
            overwrite: true,
            range_only: true,
            loudness: Some(-14.0),
            ..Default::default()
        };
        let job = start(project, None, req, Vec::new()).expect("start composed export");
        let summary = job.wait().expect("composed export succeeds").clone();
        assert!(summary.audio, "the export includes the mixed audio");
        assert_eq!(summary.container, "mp4");
        assert!(
            output.is_file() && summary.bytes > 0,
            "the export wrote a file"
        );
        // 1..3 s at 30 fps: the compositor rendered the range only (60
        // frames), and the muxed file lasts about 2 s with both streams.
        assert_eq!(summary.frames, 60, "the range renders 60 frames, not 120");
        let info = editroom_media::probe(&output).expect("probe the export");
        let duration = info.duration.as_secs_f64();
        assert!(
            (duration - 2.0).abs() < 0.25,
            "the in/out range is exported: {duration:.3}s (expected ~2.0s)"
        );
        assert!(info.video.is_some(), "the export has a video stream");
        assert!(info.audio.is_some(), "the export has an audio stream");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "source-4s.mp4" && name != "out-2s.mp4")
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn range_exports_hand_the_in_out_span_to_the_compositor() {
        // The compositor gets the range (it renders only
        // `range_start + frame_time(i)`), never the whole timeline.
        assert_eq!(composed_render_range(true, 1.0, 3.0), Some((1.0, 3.0)));
        assert_eq!(composed_render_range(false, 1.0, 3.0), None);
        assert_eq!(composed_render_range(false, 0.0, 7.5), None);
    }
}

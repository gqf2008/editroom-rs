//! Exporting the timeline to a file, in the background.
//!
//! [`Editor::start_export`] snapshots the project and hands it to a thread
//! of its own — not to the worker pool, an export runs for minutes — which
//! plans it and runs ffmpeg through `editroom-export`. The [`ExportJob`] it
//! returns is a handle: poll [`ExportJob::progress`], read
//! [`ExportJob::result`] when [`ExportJob::is_finished`], or block in
//! [`ExportJob::wait`] (for tests and command-line tools).
//!
//! Only one export runs per editor: a second [`Editor::start_export`] while
//! one is in flight is [`EditorError::Busy`]. When the editor is dropped
//! with an export in flight, the export is cancelled — ffmpeg is killed and
//! the partial file removed by `editroom-export` — and the thread is joined
//! within the editor's shutdown budget.
//!
//! Shared state is three atomics and a `OnceLock`: progress in per-mille
//! (never goes backwards), the cancel flag, and the result once it is in.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Instant;

use editroom_export::ExportReport;
use editroom_project::Project;

use crate::Editor;
use crate::error::EditorError;
use crate::jobs::{join_one, try_spawn};

/// An export in flight or finished: a shared handle, cheap to clone.
#[derive(Clone)]
pub struct ExportJob {
    state: Arc<ExportState>,
}

/// What the export thread and its handles share.
pub(crate) struct ExportState {
    pub(crate) output: PathBuf,
    /// 0…1000, per-mille of the planned length; 1000 once finished well.
    pub(crate) progress: AtomicU32,
    pub(crate) cancelled: AtomicBool,
    /// Set exactly once, when the export thread is done.
    pub(crate) result: OnceLock<Result<ExportReport, EditorError>>,
    /// Signalled when `result` is set, for `wait`.
    pub(crate) done: Mutex<()>,
    pub(crate) done_cv: Condvar,
    /// The thread, for a bounded join when the editor shuts down.
    pub(crate) thread: Mutex<Option<crate::jobs::Tracked>>,
}

impl ExportState {
    pub(crate) fn new(output: PathBuf) -> ExportState {
        ExportState {
            output,
            progress: AtomicU32::new(0),
            cancelled: AtomicBool::new(false),
            result: OnceLock::new(),
            done: Mutex::new(()),
            done_cv: Condvar::new(),
            thread: Mutex::new(None),
        }
    }

    /// Records the outcome, bumps progress to done on success and wakes
    /// `wait`.
    pub(crate) fn finish(&self, outcome: Result<ExportReport, EditorError>) {
        if outcome.is_ok() {
            self.progress.store(1000, Ordering::SeqCst);
        }
        let _ = self.result.set(outcome);
        drop(self.done.lock());
        self.done_cv.notify_all();
    }
}

impl std::fmt::Debug for ExportJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportJob")
            .field("output", &self.state.output)
            .field("progress", &self.progress())
            .field("finished", &self.is_finished())
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl ExportJob {
    /// Wraps a shared state (used by the composed export path).
    pub(crate) fn from_state(state: Arc<ExportState>) -> ExportJob {
        ExportJob { state }
    }

    /// The file being written.
    pub fn output(&self) -> &Path {
        &self.state.output
    }

    /// How far along the export is, 0.0 to 1.0. Moves forward only; reaches
    /// 1.0 when the export finished. With the stream-copy strategy ffmpeg
    /// reports little along the way, so it may jump.
    pub fn progress(&self) -> f64 {
        f64::from(self.state.progress.load(Ordering::SeqCst)) / 1000.0
    }

    /// Whether the export thread is done — well, cancelled or failed.
    pub fn is_finished(&self) -> bool {
        self.state.result.get().is_some()
    }

    /// The outcome, once [`ExportJob::is_finished`].
    pub fn result(&self) -> Option<&Result<ExportReport, EditorError>> {
        self.state.result.get()
    }

    /// Blocks until the export is done and returns its outcome.
    pub fn wait(&self) -> Result<&ExportReport, &EditorError> {
        if let Some(result) = self.state.result.get() {
            return result.as_ref();
        }
        let mut done = match self.state.done.lock() {
            Ok(done) => done,
            Err(poisoned) => poisoned.into_inner(),
        };
        while self.state.result.get().is_none() {
            done = match self.state.done_cv.wait(done) {
                Ok(done) => done,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        self.state
            .result
            .get()
            .map(Result::as_ref)
            .expect("the result is set before the notification")
    }

    /// Asks for the export to stop. ffmpeg is killed and the partial file
    /// removed; [`ExportJob::result`] ends up `Err(Export(Cancelled))`.
    /// No effect once the export finished.
    pub fn cancel(&self) {
        self.state.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether [`ExportJob::cancel`] was called.
    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    /// What the editor calls when it is dropped: cancel if still running,
    /// then join the thread if it stops by `deadline`.
    pub(crate) fn shutdown(&self, deadline: Instant) {
        if !self.is_finished() {
            self.cancel();
        }
        let thread = self
            .state
            .thread
            .lock()
            .ok()
            .and_then(|mut thread| thread.take());
        if let Some(thread) = thread
            && !join_one(thread, deadline)
        {
            eprintln!(
                "editroom-editor: the export is still stopping; its thread exits once ffmpeg has been reaped"
            );
        }
    }
}

impl Editor {
    /// Starts exporting the timeline as it is now to `output`, on a thread
    /// of its own, and returns the handle to watch it by.
    ///
    /// ffmpeg is looked for first (`editroom_export::locate_ffmpeg`); none
    /// found is an error right here. Planning and running happen on the
    /// thread: anything the timeline holds that this phase can't export
    /// comes back as `Err(Export(Unsupported))` in [`ExportJob::result`],
    /// not from this call.
    pub fn start_export(&mut self, output: PathBuf) -> Result<ExportJob, EditorError> {
        self.start_export_with(output, false)
    }

    /// [`Editor::start_export`] with an explicit overwrite decision: an
    /// existing target is refused unless `overwrite` is true. Regardless of
    /// that, a target that is the project file or one of the source assets
    /// is always refused. The write itself is atomic (temp file in the same
    /// directory, renamed into place on success).
    pub fn start_export_with(
        &mut self,
        output: PathBuf,
        overwrite: bool,
    ) -> Result<ExportJob, EditorError> {
        // The slot of an export that has finished frees up for the next one.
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
        if let Some(project) = self.project_path.as_deref() {
            let project = std::path::absolute(project)?;
            if project == target {
                return Err(EditorError::Unsupported(format!(
                    "refusing to export over the project file {}",
                    target.display()
                )));
            }
        }
        for asset in &self.project.assets {
            let asset_path = Path::new(asset.url());
            if let Ok(abs) = std::path::absolute(asset_path)
                && abs == target
            {
                return Err(EditorError::Unsupported(format!(
                    "refusing to export over source media {}",
                    target.display()
                )));
            }
        }
        if target.is_dir() {
            return Err(EditorError::Unsupported(format!(
                "export target {} is a directory",
                target.display()
            )));
        }
        if target.exists() && !overwrite {
            return Err(EditorError::Unsupported(format!(
                "export target {} already exists; choose another path or pass --overwrite",
                target.display()
            )));
        }
        let ffmpeg = editroom_export::locate_ffmpeg().ok_or(EditorError::Export(
            editroom_export::ExportError::FfmpegNotFound,
        ))?;
        let state = Arc::new(ExportState {
            output: target,
            progress: AtomicU32::new(0),
            cancelled: AtomicBool::new(false),
            result: OnceLock::new(),
            done: Mutex::new(()),
            done_cv: Condvar::new(),
            thread: Mutex::new(None),
        });
        let thread = try_spawn("editroom-editor-export", {
            let state = Arc::clone(&state);
            let project = self.project.clone();
            move || {
                let outcome = export_project(&state, &project, &ffmpeg);
                if outcome.is_ok() {
                    state.progress.store(1000, Ordering::SeqCst);
                }
                let _ = state.result.set(outcome);
                drop(state.done.lock());
                state.done_cv.notify_all();
            }
        })
        .map_err(|error| {
            eprintln!("editroom-editor: cannot start the export thread: {error}");
            EditorError::Io(error)
        })?;
        if let Ok(mut slot) = state.thread.lock() {
            *slot = Some(thread);
        }
        let job = ExportJob { state };
        self.export = Some(job.clone());
        Ok(job)
    }

    /// The export that is running or just finished, if the handle was not
    /// kept when it started.
    pub fn active_export(&self) -> Option<&ExportJob> {
        self.export.as_ref()
    }
}

/// Plans and runs the export for `project`, reporting progress into `state`.
fn export_project(
    state: &ExportState,
    project: &Project,
    ffmpeg: &Path,
) -> Result<ExportReport, EditorError> {
    let plan = editroom_export::plan(project, ffmpeg)?;
    let mut reported = 0u32;
    let report = editroom_export::export(
        &plan,
        ffmpeg,
        &state.output,
        &mut |step| {
            // `export` only passes finite, forward-moving stamps; the total
            // is the plan's and positive, but never divide by nothing.
            let total = if step.total.is_finite() && step.total > 0.0 {
                step.total
            } else {
                1.0
            };
            let per_mille = ((step.out_time / total).clamp(0.0, 1.0) * 1000.0) as u32;
            if per_mille > reported {
                reported = per_mille;
                state.progress.store(per_mille, Ordering::SeqCst);
            }
        },
        &state.cancelled,
    )?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread the OS refuses to start must fail start_export right away:
    /// returning a job whose `wait()` never wakes would hang the caller.
    #[test]
    fn a_failed_export_thread_start_is_reported_and_frees_the_slot() {
        if editroom_export::locate_ffmpeg().is_none() {
            eprintln!("SKIPPED: no ffmpeg on this machine");
            return;
        }
        let mut editor = Editor::empty();
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-editor-tests").join("export-spawn-fail");
        std::fs::create_dir_all(&dir).expect("scratch dir");

        crate::jobs::fail_next_spawn();
        let error = editor
            .start_export(dir.join("never.mp4"))
            .expect_err("a failed thread start is an error");
        assert!(matches!(error, EditorError::Io(_)), "{error}");
        assert!(editor.active_export().is_none(), "no job occupies the slot");

        let job = editor
            .start_export(dir.join("empty.mp4"))
            .expect("the slot is still usable");
        let error = job.wait().expect_err("an empty timeline exports nothing");
        assert!(
            matches!(error, EditorError::Export(_)),
            "the job still runs and reports its result: {error}"
        );
    }
}

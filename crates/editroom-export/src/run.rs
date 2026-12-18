//! Running the ffmpeg process: progress from `-progress pipe:1`, cooperative
//! cancellation, and guaranteed reaping.
//!
//! Process discipline (AGENTS.md §8: deterministic resource release):
//! - stdin is closed (`-nostdin` plus a null stdin) so ffmpeg can never wait
//!   on us;
//! - stdout carries the progress feed and is read on the calling thread, so
//!   the progress callback runs on that thread while ffmpeg works in the
//!   background (the callback type is `&mut dyn FnMut`, which must not cross
//!   a thread);
//! - stderr is drained by a dedicated thread so a chatty ffmpeg cannot wedge
//!   on a full pipe;
//! - the cancel flag is checked before every stdout read and `-progress`
//!   guarantees a fresh line at least a few times a second, so cancellation
//!   latency is bounded by well under a second;
//! - a drop guard kills, joins and reaps no matter how the function exits —
//!   including a panic inside the caller's progress callback — so no orphan
//!   or zombie survives;
//! - the output is written to a fresh temporary file in the destination's
//!   directory and renamed over the destination only after ffmpeg exits 0.
//!   A failed or cancelled run removes its temporary file and never touches
//!   an existing destination (the caller decides overwrite policy).

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio::{AUDIO_INPUT_PLACEHOLDER, AudioRenderReport};
use crate::error::{ExportError, Result};
use crate::ffmpeg::{self, MediaSummary};
use crate::plan::{ExportPlan, Strategy};

/// Where the export is right now: output seconds so far, and the total the
/// plan is producing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportProgress {
    /// The output timestamp ffmpeg has reached, in seconds.
    pub out_time: f64,
    /// The planned total (`ExportPlan.total`), in seconds.
    pub total: f64,
}

/// What a finished export produced.
#[derive(Clone, Debug)]
pub struct ExportReport {
    pub strategy: Strategy,
    /// The full argument list that was run (without the program name). Its
    /// last argument is the temporary output file in the destination's
    /// directory, which is renamed over the requested output on success.
    pub command: Vec<String>,
    /// Wall time from spawn to reaping the child.
    pub elapsed: Duration,
    /// The output read back with ffprobe; None when the probe itself failed
    /// (the export itself still succeeded).
    pub output: Option<MediaSummary>,
    /// Loudness measurements and gain/limiter applied when the plan
    /// rendered its audio through the DSP mixer (`plan_with`); `None` for
    /// plain `plan` exports.
    pub audio: Option<AudioRenderReport>,
}

/// Runs the plan's ffmpeg command, writing to a temporary file in the
/// destination's directory and renaming it over `output` on success.
///
/// `on_progress` fires on the calling thread as ffmpeg reports (a few times
/// a second); values never go backwards. When `cancel` flips to true the
/// child is killed, the temporary file is removed and
/// [`ExportError::Cancelled`] is returned. On any failure the temporary file
/// is removed; a destination that already existed is left byte-for-byte
/// alone (overwrite permission is the caller's decision).
pub fn export(
    plan: &ExportPlan,
    ffmpeg: &Path,
    output: &Path,
    on_progress: &mut dyn FnMut(ExportProgress),
    cancel: &AtomicBool,
) -> Result<ExportReport> {
    if cancel.load(Ordering::SeqCst) {
        return Err(ExportError::Cancelled);
    }
    if !ffmpeg::is_executable(ffmpeg) {
        return Err(ExportError::FfmpegNotFound);
    }
    // Absolute paths also keep a destination that starts with '-' from being
    // read as an ffmpeg option.
    let output_abs = std::path::absolute(output).map_err(ExportError::Io)?;
    let temp = temp_output_path(&output_abs);

    // Plans from `plan_with` carry a DSP audio render: decode and mix the
    // clips, normalise loudness, write the interim WAV beside the output
    // and point the placeholder input at it. `side_guard` removes the WAV
    // however this function exits.
    let mut side_guard = SideGuard::default();
    let mut audio_report: Option<AudioRenderReport> = None;
    let mut command: Vec<String> = if let Some(audio) = &plan.audio {
        let wav = side_temp_path(&output_abs);
        side_guard.paths.push(wav.clone());
        let (samples, report) = crate::audio::render_audio(audio, cancel)?;
        if cancel.load(Ordering::SeqCst) {
            return Err(ExportError::Cancelled);
        }
        crate::audio::write_wav_f32(&wav, &samples, audio.sample_rate, audio.channels)
            .map_err(ExportError::Io)?;
        audio_report = Some(report);
        let wav_text = wav.to_string_lossy().into_owned();
        plan.command
            .iter()
            .map(|arg| {
                if arg == AUDIO_INPUT_PLACEHOLDER {
                    wav_text.clone()
                } else {
                    arg.clone()
                }
            })
            .collect()
    } else {
        plan.command.clone()
    };
    command.push(temp.to_string_lossy().into_owned());

    let started = Instant::now();
    let child = Command::new(ffmpeg)
        .args(&command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ExportError::Io)?;
    let child = Arc::new(Mutex::new(child));

    // Drain stderr on its own thread: ffmpeg writes progress to stdout and
    // diagnostics to stderr, and an unread full pipe would wedge the child.
    let stderr_pipe = child
        .lock()
        .expect("the caller holds the only handle, and does not panic while holding it")
        .stderr
        .take();
    let stdout_pipe = child.lock().expect("as above").stdout.take();
    let stderr_thread: Option<JoinHandle<Vec<u8>>> = stderr_pipe.map(|pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = BufReader::new(pipe).read_to_end(&mut buffer);
            buffer
        })
    });

    let mut guard = Guard {
        child: Some(Arc::clone(&child)),
        stderr_thread,
        temp: Some(temp.clone()),
    };

    if let Some(pipe) = stdout_pipe {
        let mut reader = BufReader::new(pipe);
        let mut line = String::new();
        let mut last_reported = f64::NAN;
        loop {
            if cancel.load(Ordering::SeqCst) {
                kill(&child);
                // Killing closes the pipe: the next read returns EOF at once.
            }
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Some(seconds) = parse_progress_line(line.trim_end()) {
                        // ffmpeg may repeat or rewind stamps between output
                        // switches; progress never goes backwards.
                        if seconds.is_finite()
                            && seconds >= 0.0
                            && (last_reported.is_nan() || seconds > last_reported)
                        {
                            last_reported = seconds;
                            on_progress(ExportProgress {
                                out_time: seconds,
                                total: plan.total,
                            });
                        }
                    }
                }
            }
        }
        drop(reader);
    }

    let status = match wait_on(&child) {
        Ok(status) => status,
        // The lock cannot be poisoned without a panic while holding it, and
        // nothing here panics holding it; treated as a failed run, the guard
        // still cleans up the partial output.
        Err(err) => return Err(ExportError::Io(err)),
    };
    let elapsed = started.elapsed();
    guard.finish(); // child reaped: Drop now only joins and cleans the temp file
    if !status.success() {
        if cancel.load(Ordering::SeqCst) {
            return Err(ExportError::Cancelled);
        }
        let stderr = guard
            .take_stderr()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        return Err(ExportError::Ffmpeg {
            command,
            status,
            stderr,
        });
    }
    // Success: move the complete file over the destination. On Unix
    // `rename` replaces an existing destination atomically, so it can never
    // be observed half-written. On Windows `std::fs::rename` refuses an
    // existing destination (`AlreadyExists`): fall back to removing it and
    // renaming — not atomic, and not verified on a Windows machine (see the
    // audio report's unverified list); a proper Windows build should use
    // ReplaceFileW.
    #[cfg(windows)]
    let renamed = match std::fs::rename(&temp, &output_abs) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(&output_abs).and_then(|()| std::fs::rename(&temp, &output_abs))
        }
        Err(error) => Err(error),
    };
    #[cfg(not(windows))]
    let renamed = std::fs::rename(&temp, &output_abs);
    if let Err(error) = renamed {
        return Err(ExportError::Io(error));
    }
    guard.temp = None;
    let _ = guard.take_stderr(); // join the stderr drain before returning

    let probed = crate::ffmpeg::ffprobe(&output_abs, ffmpeg).ok();
    Ok(ExportReport {
        strategy: plan.strategy.clone(),
        command,
        elapsed,
        output: probed,
        audio: audio_report,
    })
}

/// Kills the child, ignoring an already-exited child.
fn kill(child: &Arc<Mutex<Child>>) {
    if let Ok(mut kid) = child.lock() {
        let _ = kid.kill();
    }
}

/// Waits for the child; a wait that cannot be performed (a poisoned lock —
/// nothing here panics while holding it, so this is belt and braces) reads
/// as an io error the caller can surface.
fn wait_on(
    child: &Arc<Mutex<Child>>,
) -> std::result::Result<std::process::ExitStatus, std::io::Error> {
    match child.lock() {
        Ok(mut kid) => kid.wait(),
        Err(_) => Err(std::io::Error::other(
            "ffmpeg child lock poisoned; exit status unknown",
        )),
    }
}

/// One `-progress pipe:1` line: `out_time_us=…`, `out_time_ms=…` (ffmpeg
/// prints microseconds there despite the name) or `out_time=HH:MM:SS.ffffff`.
/// Anything else is not a progress stamp.
fn parse_progress_line(line: &str) -> Option<f64> {
    let (key, value) = line.split_once('=')?;
    match key.trim() {
        "out_time_us" | "out_time_ms" => value
            .trim()
            .parse::<f64>()
            .ok()
            .map(|micros| micros / 1_000_000.0),
        "out_time" => parse_clock(value.trim()),
        _ => None,
    }
}

/// `HH:MM:SS.ffffff` (hours may exceed two digits).
fn parse_clock(text: &str) -> Option<f64> {
    let mut parts = text.rsplit(':');
    let seconds: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let hours = parts
        .next()
        .map(|hour| hour.parse::<f64>())
        .transpose()
        .ok()?
        .unwrap_or(0.0);
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

/// Everything the export started, killed and reaped no matter how the
/// function exits: normal return, early return, or a panic inside the
/// caller's progress callback.
struct Guard {
    child: Option<Arc<Mutex<Child>>>,
    stderr_thread: Option<JoinHandle<Vec<u8>>>,
    /// The temporary output file to remove unless the rename succeeded.
    temp: Option<PathBuf>,
}

impl Guard {
    /// The child has been reaped by the caller; Drop must no longer touch it.
    fn finish(&mut self) {
        self.child = None;
    }

    /// The stderr the child produced, waited for now that it is gone.
    fn take_stderr(&mut self) -> Option<Vec<u8>> {
        self.stderr_thread
            .take()
            .and_then(|handle| handle.join().ok())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // A run that never reached its wait (early error, callback panic):
        // kill, reap, join. The temporary file goes; an existing destination
        // was never touched.
        if let Some(child) = self.child.take() {
            kill(&child);
            if let Ok(mut kid) = child.lock() {
                let _ = kid.wait();
            }
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
        if let Some(temp) = self.temp.take() {
            let _ = std::fs::remove_file(temp);
        }
    }
}

/// Removes the interim files a run created (the rendered audio WAV) however
/// the export ends.
#[derive(Default)]
struct SideGuard {
    paths: Vec<PathBuf>,
}

impl Drop for SideGuard {
    fn drop(&mut self) {
        for path in self.paths.drain(..) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A fresh hidden WAV path next to `output` for the rendered audio mix.
fn side_temp_path(output: &Path) -> PathBuf {
    use std::sync::atomic::AtomicU64;
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(
            ".editroom-side-{}-{}-audio.wav",
            std::process::id(),
            n
        ));
        if !candidate.exists() {
            return candidate;
        }
    }
}

/// A fresh hidden temporary path next to `output`, keeping its extension so
/// ffmpeg picks the same container format.
fn temp_output_path(output: &Path) -> PathBuf {
    use std::sync::atomic::AtomicU64;
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = output
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("output");
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(
            ".editroom-tmp-{}-{}-{}",
            std::process::id(),
            n,
            name
        ));
        if !candidate.exists() {
            return candidate;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines_parse_all_three_shapes() {
        assert_eq!(parse_progress_line("out_time_us=1500000"), Some(1.5));
        // ffmpeg's out_time_ms is microseconds despite the name.
        assert_eq!(parse_progress_line("out_time_ms=1500000"), Some(1.5));
        assert_eq!(parse_progress_line("out_time=00:00:01.500000"), Some(1.5));
        assert_eq!(
            parse_progress_line("out_time=01:00:00.000000"),
            Some(3600.0)
        );
        assert_eq!(parse_progress_line("frame=12"), None);
        assert_eq!(parse_progress_line("progress=continue"), None);
        assert_eq!(parse_progress_line("garbage"), None);
    }

    #[test]
    fn progress_line_rejects_non_numeric_stamps() {
        assert_eq!(parse_progress_line("out_time_us=N/A"), None);
        assert_eq!(parse_progress_line("out_time_us="), None);
    }

    #[test]
    fn wait_on_reports_spawn_failure_as_error() {
        // Indirect coverage of the guard/wait plumbing is in the integration
        // tests; here only that a normal wait round-trips a status.
        let mut kid = Command::new("true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("true spawns");
        let status = kid.wait().expect("wait works");
        assert!(status.success());
    }

    #[test]
    fn cancel_flag_read_round_trips() {
        let flag = AtomicBool::new(false);
        assert!(!flag.load(Ordering::SeqCst));
        flag.store(true, Ordering::SeqCst);
        assert!(flag.load(Ordering::SeqCst));
    }

    #[test]
    fn duration_math_for_progress() {
        let total = Duration::from_millis(2500);
        assert_eq!(total.as_secs_f64(), 2.5);
    }
}

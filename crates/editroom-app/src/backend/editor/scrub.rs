//! Audible playhead scrubbing (the original `Engine/AudioScrubber.swift`):
//! while the user drags the playhead with `app.audioScrubbing` on, a short
//! 80 ms snippet at the new position is played through the default audio
//! output.
//!
//! Reuse (write-before-search):
//! - the snippet shape, ease-in/ease-out envelope and streaming state come
//!   from `editroom_audio::scrub` (`ScrubBuffer`, `ScrubPlayer`,
//!   `SCRUB_RATE` = 32 kHz, `SCRUB_SNIPPET_SECS` = 0.08 s) — not re-derived;
//! - which audio clips are audible (track mute/solo, gain) and their paths,
//!   starts, speeds and gains come from `editroom_editor::timeline_map::
//!   media_timeline`, the same mapping playback uses;
//! - decoding a short stereo window from a source file uses
//!   `editroom_media::decode_audio_stereo`;
//! - the output device is cpal's default F32 device (the same crate and
//!   pin playback uses in `editroom-media/src/player.rs`).
//!
//! No audio output device (headless machines, CI, a machine with no sound
//! card): the scrubber reports why once on stderr and in the session's
//! `audio_scrub.status`, and stays silent — scrubbing never fails an edit.
//!
//! Lifecycle / cost: the snippet decode runs synchronously on the UI thread
//! but is throttled/coalesced to at most one decode every
//! [`MIN_SCRUB_INTERVAL`] (40 ms, ~25 Hz), so rapid pointer moves do not
//! decode on every event. The output stream is opened on the first scrub
//! with the switch on and **closed** (dropped) when `app.audioScrubbing` is
//! turned off (checked on the next frame refresh) or when the project is
//! reset. Audibility of the 80 ms bursts was not verified by ear.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use editroom_audio::scrub::{SCRUB_RATE, SCRUB_SNIPPET_SECS, ScrubPlayer};
use editroom_editor::Editor;
use editroom_project::Project;

use super::EditorBackend;

/// Minimum time between two decoded/played scrub snippets (throttle /
/// coalesce: ~25 snippets per second at most, even for rapid pointer moves).
pub const MIN_SCRUB_INTERVAL: Duration = Duration::from_millis(40);

/// How often the output stream's error callback may print to stderr after the
/// first error. cpal calls the callback at the device rate when a device
/// starts failing, so an un-throttled `eprintln!` there floods stderr.
pub const ERROR_LOG_INTERVAL: Duration = Duration::from_secs(10);

/// Rate limiter for the cpal error callback: the first error is reported at
/// once, then at most one line per [`ERROR_LOG_INTERVAL`] carrying how many
/// errors were suppressed in between.
#[derive(Debug, Default)]
pub struct ErrorLog {
    last: Option<std::time::Instant>,
    suppressed: u64,
}

impl ErrorLog {
    /// Records one callback error at `now`; returns the stderr line to print
    /// (or `None` when it is throttled away).
    pub fn on_error(
        &mut self,
        now: std::time::Instant,
        error: &dyn std::fmt::Display,
    ) -> Option<String> {
        match self.last {
            None => {
                self.last = Some(now);
                Some(format!("editroom-app: audio scrub output error: {error}"))
            }
            Some(last) if now.saturating_duration_since(last) >= ERROR_LOG_INTERVAL => {
                let suppressed = std::mem::take(&mut self.suppressed);
                self.last = Some(now);
                Some(format!(
                    "editroom-app: audio scrub output error: {error} ({suppressed} more since the last report)"
                ))
            }
            Some(_) => {
                self.suppressed += 1;
                None
            }
        }
    }
}

/// State the cpal callback touches: the snippet to play and where in it the
/// player is. The callback only holds this lock for the copy/process.
struct Shared {
    samples: Vec<f32>,
    player: ScrubPlayer,
}

/// An open default output stream that can play one 80 ms scrub snippet at a
/// time.
pub struct ScrubAudio {
    shared: Arc<Mutex<Shared>>,
    /// Kept alive so the stream keeps running while this is alive.
    _stream: cpal::Stream,
}

impl ScrubAudio {
    /// Opens the default output device (F32 only, the format the media
    /// player also requires) and starts a quiet stream. `Err(reason)` means
    /// no audible scrubbing is possible; the caller degrades gracefully.
    pub fn open() -> Result<ScrubAudio, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no default audio output device".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|error| format!("no default output config: {error}"))?;
        let format = supported.sample_format();
        if !matches!(format, cpal::SampleFormat::F32) {
            return Err(format!(
                "output sample format {format:?} is not F32; audio scrubbing is silent"
            ));
        }
        let config: cpal::StreamConfig = supported.into();
        let channels = usize::from(config.channels).max(1);
        let device_rate = f64::from(config.sample_rate.max(1));
        let shared = Arc::new(Mutex::new(Shared {
            samples: Vec::new(),
            player: ScrubPlayer::default(),
        }));
        let cb_shared = Arc::clone(&shared);
        let errors = Arc::new(Mutex::new(ErrorLog::default()));
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                    fill_scrub_output(data, channels, device_rate, &cb_shared);
                },
                move |error| {
                    let line = errors
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .on_error(std::time::Instant::now(), &error);
                    if let Some(line) = line {
                        eprintln!("{line}");
                    }
                },
                None,
            )
            .map_err(|error| format!("cannot build audio output stream: {error}"))?;
        stream
            .play()
            .map_err(|error| format!("cannot start audio output stream: {error}"))?;
        Ok(ScrubAudio {
            shared,
            _stream: stream,
        })
    }

    /// Starts playing `samples` (interleaved stereo f32 at 32 kHz, starting
    /// at the scrubbed position) from the beginning of its 80 ms envelope.
    pub fn play(&self, samples: Vec<f32>) {
        let mut state = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        state.samples = samples;
        state.player.play(0.0);
    }

    /// Silences any snippet in flight (playhead released).
    pub fn stop(&self) {
        let mut state = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        state.player.stop();
    }
}

/// The cpal callback body, kept free of device types so the resampling and
/// envelope can be unit-tested: processes the 32 kHz stereo snippet with
/// [`ScrubPlayer`] and linearly resamples it to the device rate.
fn fill_scrub_output(
    data: &mut [f32],
    channels: usize,
    device_rate: f64,
    shared: &Arc<Mutex<Shared>>,
) {
    let channels = channels.max(1);
    let frames = data.len() / channels;
    let need = ((frames as f64) * f64::from(SCRUB_RATE) / device_rate).ceil() as usize + 2;
    let rendered = {
        let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
        let Shared { samples, player } = &mut *state;
        player.process(samples, need)
    };
    let ratio = f64::from(SCRUB_RATE) / device_rate;
    for frame in 0..frames {
        let src = frame as f64 * ratio;
        let index = src.floor() as usize;
        let frac = (src - index as f64) as f32;
        let at = |channel: usize| -> f32 {
            let a = rendered.get(index * 2 + channel).copied().unwrap_or(0.0);
            let b = rendered
                .get((index + 1) * 2 + channel)
                .copied()
                .unwrap_or(0.0);
            a + (b - a) * frac
        };
        let base = frame * channels;
        if channels == 1 {
            data[base] = 0.5 * (at(0) + at(1));
        } else {
            data[base] = at(0);
            data[base + 1] = at(1);
            for channel in 2..channels {
                data[base + channel] = 0.0;
            }
        }
    }
}

/// Mixes the 80 ms scrub snippet starting at timeline time `at` from every
/// audible audio clip (track mute/solo and gains applied by
/// `media_timeline`). Returns the interleaved stereo 32 kHz samples and how
/// many clips contributed. A position with no audio yields silence.
pub fn build_scrub_window(project: &Project, at: f64) -> (Vec<f32>, usize) {
    let rate = f64::from(SCRUB_RATE);
    let frames = (SCRUB_SNIPPET_SECS * rate).round() as usize;
    let mut out = vec![0.0_f32; frames * 2];
    let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
    let window_end = at + frames as f64 / rate;
    let timeline = editroom_editor::timeline_map::media_timeline(project);
    let mut contributors = 0usize;
    for clip in &timeline.audio {
        if !clip.audible {
            continue;
        }
        let start = clip.start.as_secs_f64();
        let end = start + clip.duration.as_secs_f64();
        let from = at.max(start);
        let to = window_end.min(end);
        if to <= from {
            continue;
        }
        let speed = if clip.speed.is_finite() && clip.speed > 0.0 {
            clip.speed
        } else {
            1.0
        };
        let source_start = clip.source_start.as_secs_f64();
        let src_from = (source_start + (from - start) * speed).max(0.0);
        let src_to = (source_start + (to - start) * speed).max(src_from);
        if src_to <= src_from {
            continue;
        }
        match editroom_media::decode_audio_stereo(
            &clip.path,
            Duration::try_from_secs_f64(src_from).unwrap_or(Duration::ZERO),
            Duration::try_from_secs_f64(src_to).unwrap_or(Duration::ZERO),
            SCRUB_RATE,
        ) {
            Ok(pcm) => {
                let offset_frames = ((from - at) * rate).round().max(0.0) as usize;
                let available = pcm.samples.len() / 2;
                for frame in 0..available {
                    let target = offset_frames + frame;
                    if target >= frames {
                        break;
                    }
                    out[target * 2] += pcm.samples[frame * 2] * clip.gain;
                    out[target * 2 + 1] += pcm.samples[frame * 2 + 1] * clip.gain;
                }
                contributors += 1;
            }
            Err(error) => {
                eprintln!(
                    "editroom-app: audio scrub could not decode {}: {error}",
                    clip.path.display()
                );
            }
        }
    }
    (out, contributors)
}

/// Called by the shell when the playhead is dragged with audio scrubbing on.
/// Hot-reloads the `app.audioScrubbing` switch on every call (a switch turned
/// off in the settings file silences it without a restart). No output device
/// degrades to silence with the reason recorded once on stderr and in
/// `audio_scrub.status`.
pub(super) fn scrub_audio(backend: &mut EditorBackend, at: f64) {
    use editroom_settings::{Settings, keys};
    backend.scrub_requests += 1;
    backend.scrub_last_time = Some(at);
    if !Settings::current().bool(keys::app::AUDIO_SCRUBBING) {
        // Close the output stream when the switch is off.
        if let Some(audio) = backend.scrub.take() {
            audio.stop();
        }
        backend.scrub_status = "off".to_string();
        return;
    }
    if !should_play_scrub(backend.scrub_last_play, std::time::Instant::now()) {
        // Coalesce rapid drag/skim events: skip this decode/restart.
        return;
    }
    if backend.scrub.is_none() && backend.scrub_unavailable.is_none() {
        match ScrubAudio::open() {
            Ok(audio) => {
                eprintln!(
                    "editroom-app: audio scrubbing stream opened (default output device; \
                     audibility not ear-verified)"
                );
                backend.scrub = Some(audio);
                backend.scrub_status = "ready".to_string();
            }
            Err(reason) => {
                eprintln!("editroom-app: audio scrubbing unavailable: {reason}");
                backend.scrub_status = format!("unavailable: {reason}");
                backend.scrub_unavailable = Some(reason);
            }
        }
    }
    let (Some(audio), Some(editor)) = (backend.scrub.as_ref(), backend.editor.as_ref()) else {
        return;
    };
    let (samples, contributors) = build_scrub_window(editor.project(), at);
    audio.play(samples);
    backend.scrub_last_play = Some(std::time::Instant::now());
    backend.scrub_played += 1;
    backend.scrub_clips = contributors;
    backend.scrub_status = if contributors == 0 {
        "ready (no audio at playhead)".to_string()
    } else {
        format!("ready ({contributors} clip(s))")
    };
}

/// Whether a scrub request at `now` is due: the first one always is, later
/// ones at most once per [`MIN_SCRUB_INTERVAL`] (rapid playhead drags and
/// skim moves coalesce into one decode/restart instead of piling up).
fn should_play_scrub(last_play: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last_play.is_none_or(|last| now.saturating_duration_since(last) >= MIN_SCRUB_INTERVAL)
}

/// Silences a snippet in flight when the playhead drag ends (and when
/// skimming ends, see `content.rs`).
pub(super) fn stop_scrub(backend: &mut EditorBackend) {
    if let Some(audio) = &backend.scrub {
        audio.stop();
    }
}

/// A one-line description for the status area and the E2E state snapshot.
pub(super) fn scrub_state(backend: &EditorBackend) -> serde_json::Value {
    serde_json::json!({
        "enabled": editroom_settings::Settings::current()
            .bool(editroom_settings::keys::app::AUDIO_SCRUBBING),
        "status": backend.scrub_status,
        "device": if backend.scrub.is_some() {
            "open"
        } else if backend.scrub_unavailable.is_some() {
            "unavailable"
        } else {
            "not_opened"
        },
        "requests": backend.scrub_requests,
        "played": backend.scrub_played,
        "clips": backend.scrub_clips,
        "last_time": backend.scrub_last_time,
    })
}

impl EditorBackend {
    /// The current editor session (for tests inside this module).
    #[cfg_attr(not(test), allow(dead_code))]
    fn editor_for_test(&self) -> Option<&Editor> {
        self.editor.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_project_scrubs_silence_and_counts_no_clips() {
        let project = Project::default();
        let (samples, clips) = build_scrub_window(&project, 1.0);
        let frames = (SCRUB_SNIPPET_SECS * f64::from(SCRUB_RATE)).round() as usize;
        assert_eq!(samples.len(), frames * 2);
        assert!(samples.iter().all(|s| *s == 0.0));
        assert_eq!(clips, 0);
        // Non-finite / negative positions are clamped, never panic.
        let (_, clips) = build_scrub_window(&project, f64::NAN);
        assert_eq!(clips, 0);
        let (_, clips) = build_scrub_window(&project, -5.0);
        assert_eq!(clips, 0);
    }

    #[test]
    fn output_without_a_snippet_is_silent_at_any_device_rate() {
        let shared = Arc::new(Mutex::new(Shared {
            samples: vec![0.5; 2560 * 2],
            player: ScrubPlayer::default(),
        }));
        for (channels, rate) in [(2usize, 48_000.0), (2, 44_100.0), (1, 22_050.0)] {
            let frames = 512;
            let mut data = vec![1.0_f32; frames * channels];
            fill_scrub_output(&mut data, channels, rate, &shared);
            assert!(data.iter().all(|s| *s == 0.0), "{channels} ch @ {rate}");
        }
        // After play() the envelope produces non-zero samples and decays to
        // silence once the 80 ms snippet is over.
        shared.lock().unwrap().player.play(0.0);
        let mut data = vec![0.0_f32; 4096 * 2];
        fill_scrub_output(&mut data, 2, 48_000.0, &shared);
        assert!(data.iter().any(|s| s.abs() > 0.0));
    }

    #[test]
    fn output_errors_are_logged_once_then_rate_limited() {
        use std::time::Instant;
        let mut log = ErrorLog::default();
        let t0 = Instant::now();
        // The first error is printed at once.
        let first = log.on_error(t0, &"device unplugged").expect("first line");
        assert!(first.contains("device unplugged"), "{first}");
        // A burst of errors inside the interval prints nothing.
        for ms in [1u64, 50, 500, 9_999] {
            assert!(
                log.on_error(t0 + Duration::from_millis(ms), &"device unplugged")
                    .is_none(),
                "error at +{ms} ms must be suppressed"
            );
        }
        // Once the interval has passed, one line reports the suppressed count.
        let later = log
            .on_error(t0 + ERROR_LOG_INTERVAL, &"device unplugged")
            .expect("rate-limited line");
        assert!(later.contains("4 more"), "{later}");
        // And the limiter starts a new window.
        assert!(
            log.on_error(
                t0 + ERROR_LOG_INTERVAL + Duration::from_millis(1),
                &"device unplugged"
            )
            .is_none()
        );
    }

    #[test]
    fn scrub_requests_are_throttled_to_one_per_min_interval() {
        use std::time::Instant;
        let t0 = Instant::now();
        assert!(should_play_scrub(None, t0), "the first scrub plays");
        assert!(
            !should_play_scrub(Some(t0), t0 + Duration::from_millis(1)),
            "a request 1 ms later is coalesced"
        );
        assert!(
            !should_play_scrub(Some(t0), t0 + MIN_SCRUB_INTERVAL - Duration::from_millis(1)),
            "just under the interval is still coalesced"
        );
        assert!(
            should_play_scrub(Some(t0), t0 + MIN_SCRUB_INTERVAL),
            "at the interval the next snippet plays"
        );
    }

    #[test]
    fn the_editor_backend_starts_with_no_scrub_requests() {
        let backend = EditorBackend::new(Editor::empty());
        assert!(backend.editor_for_test().is_some());
        let state = scrub_state(&backend);
        assert_eq!(state["requests"], 0);
        assert_eq!(state["device"], "not_opened");
    }
}

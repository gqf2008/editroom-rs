//! The playback engine's public shell. A `Player` is a cheap
//! `Clone + Send + Sync` handle; every method is non-blocking and may be
//! called from the UI thread. Two worker threads (audio render, video
//! decode/present) and the cpal output callback do the work; see
//! `engine.rs` for the loops and `clock.rs` for the master clock.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig};

use crate::clock::{MediaClock, TransportClock, make_audio_clock};
use crate::engine::{BackendReport, EngineShared, StatsLog, spawn};
use crate::error::Result;
use crate::frame::BgraFrame;
use crate::ring::RingBuffer;
use crate::timeline::Timeline;
use crate::video::VideoBackend;

/// Counters for playback quality. All monotonic since `open`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerStats {
    /// Video frames decoded (any backend).
    pub frames_decoded: u64,
    /// Frames actually shown at their scheduled slot.
    pub frames_shown: u64,
    /// Frames decoded too late for their slot (skipped or shown late).
    pub frames_late: u64,
    /// Times the audio output had nothing to play (mix underran).
    pub audio_underruns: u64,
    /// Clips this player refuses to play (`speed != 1` in this step).
    pub unsupported_clips: u64,
    /// Lateness of published frames — `max(0, now − the frame's slot)` —
    /// the audio-vs-picture evidence. Zero samples until playback runs.
    pub lateness_p50: Duration,
    pub lateness_p95: Duration,
    pub lateness_max: Duration,
    pub lateness_samples: u64,
}

/// Player configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerOptions {
    pub backend: VideoBackend,
    /// `true` keeps the audio pipeline running (device open, stream started,
    /// underruns counted) but hands the device all-zero samples, and drives
    /// the transport from the system clock instead of the (possibly
    /// high-latency Bluetooth) output device's clock. Use it for tests,
    /// benchmarks and any unattended session: nothing is audible, so the
    /// playhead should track wall time rather than lag behind a device's
    /// pipeline latency.
    pub silent: bool,
    /// How far ahead of the clock the video decode horizon reaches.
    pub lead: Duration,
}

impl Default for PlayerOptions {
    fn default() -> Self {
        PlayerOptions {
            backend: VideoBackend::Software,
            silent: false,
            lead: Duration::from_millis(250),
        }
    }
}

/// What the audio output side contributes. The stream itself is built in
/// `Player::open` around the callback and stored in `PlayerInner`; the
/// rest is shared with the engine.
struct AudioOutput {
    ring: Arc<RingBuffer>,
    clock: Arc<crate::clock::Clock>,
    rate: u32,
    channels: u16,
    device_buffer_frames: u32,
    device: cpal::Device,
    config: StreamConfig,
}

/// Opens the default output device for the player: F32 interleaved at the
/// device's own configuration. `None` when there is no device or no F32
/// config — the caller falls back to the system clock. Note that `silent`
/// does *not* skip the device: the clock must stay real.
fn prepare_audio_output() -> Option<AudioOutput> {
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    let supported = device.default_output_config().ok()?;
    if supported.sample_format() != SampleFormat::F32 {
        eprintln!(
            "editroom-media: output sample format {:?} is not F32; using the system clock",
            supported.sample_format()
        );
        return None;
    }
    let config: StreamConfig = supported.into();
    let rate = config.sample_rate;
    let channels = config.channels;
    let device_buffer_frames = match config.buffer_size {
        BufferSize::Fixed(frames) => frames,
        BufferSize::Default => 512,
    };
    // One second of audio in the ring; the render loop keeps the device
    // buffer plus about half a second of that filled.
    let ring = Arc::new(RingBuffer::new(rate as usize, usize::from(channels)));
    let clock = make_audio_clock(rate, device_buffer_frames);
    Some(AudioOutput {
        ring,
        clock,
        rate,
        channels,
        device_buffer_frames,
        device,
        config,
    })
}

/// Builds, starts and returns the audio output stream around the shared
/// player state (if the machine has an audio output).
fn start_output_stream(
    shared: &Arc<EngineShared>,
    audio: Option<&AudioOutput>,
    silent: bool,
) -> Result<Option<cpal::Stream>> {
    let Some(output) = audio else {
        return Ok(None);
    };
    let callback = CallbackState {
        ring: Arc::clone(&output.ring),
        clock: Arc::clone(&output.clock),
        running: Arc::clone(&shared.running),
        ended: Arc::clone(&shared.audio_ended),
        underruns: Arc::clone(&shared.audio_underruns),
        channels: usize::from(output.channels),
        silent,
    };
    let fill = move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
        callback.fill(data);
    };
    let error = |error| eprintln!("editroom-media: audio stream error: {error}");
    let stream = output
        .device
        .build_output_stream(output.config, fill, error, None)
        .map_err(|error| {
            crate::error::Error::Audio(format!("building the output stream: {error}"))
        })?;
    stream.play().map_err(|error| {
        crate::error::Error::Audio(format!("starting the output stream: {error}"))
    })?;
    Ok(Some(stream))
}

/// What the cpal output callback touches: its own clones, nothing that
/// requires a lock. `silent` hands the device zeros while everything else
/// (clock anchoring, ring reads, underrun counting) runs normally.
struct CallbackState {
    ring: Arc<RingBuffer>,
    clock: Arc<crate::clock::Clock>,
    running: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    underruns: Arc<AtomicU64>,
    channels: usize,
    silent: bool,
}

impl CallbackState {
    /// The real-time callback: no locks, no allocation — two atomic
    /// writes for the clock, an SPSC read, one atomic increment on
    /// underrun.
    fn fill(&self, data: &mut [f32]) {
        let frames = data.len() / self.channels;
        if !self.running.load(Ordering::SeqCst) {
            for sample in data.iter_mut() {
                *sample = 0.0;
            }
            return;
        }
        self.clock.on_callback(frames as u64);
        let consumed = self.ring.read(data);
        if consumed < frames && !self.ended.load(Ordering::SeqCst) {
            // The pipeline ran dry: silence for the missing tail, and the
            // event counts even in silent mode (the pipeline is real).
            for sample in data[consumed * self.channels..].iter_mut() {
                *sample = 0.0;
            }
            self.underruns.fetch_add(1, Ordering::Relaxed);
        }
        if self.silent {
            for sample in data.iter_mut() {
                *sample = 0.0;
            }
        }
    }
}

/// The player: engine shared state, worker handles, output stream.
#[derive(Clone)]
pub struct Player {
    inner: Arc<PlayerInner>,
}

struct PlayerInner {
    shared: Arc<EngineShared>,
    handles: Mutex<Option<Vec<JoinHandle<()>>>>,
    /// The output stream lives here so that dropping the last `Player`
    /// handle stops and releases it deterministically (after the workers
    /// have been joined, see `Drop`). Never read: its `Drop` is the point.
    #[allow(dead_code)]
    stream: Mutex<Option<cpal::Stream>>,
}

impl Player {
    /// Builds a player for `timeline`. The timeline may reference files
    /// that do not exist; those clips render as gaps until `set_timeline`
    /// fixes them. The audio output opens the machine's default device
    /// (even when `silent`, so the pipeline and underrun counters are real);
    /// the device's clock is the master clock unless `silent` is set or no
    /// device is usable, where the system (wall) clock drives the transport.
    pub fn open(timeline: &Timeline, options: PlayerOptions) -> Result<Player> {
        Self::open_with(timeline, options, start_output_stream)
    }

    /// The body of [`Player::open`], with the output-stream construction
    /// injected so tests can exercise a failure before any worker is
    /// spawned. The stream is built and started *before* the two workers are
    /// spawned: a failure here drops the shared state and returns, leaving no
    /// worker threads behind (previously the workers were spawned first and
    /// leaked on a failed open).
    fn open_with(
        timeline: &Timeline,
        options: PlayerOptions,
        make_stream: impl FnOnce(
            &Arc<EngineShared>,
            Option<&AudioOutput>,
            bool,
        ) -> Result<Option<cpal::Stream>>,
    ) -> Result<Player> {
        let duration = timeline.duration();
        let audio = prepare_audio_output();
        let media_clock = match (audio.as_ref(), options.silent) {
            (Some(output), false) => MediaClock::Audio(Arc::clone(&output.clock)),
            (Some(_), true) => MediaClock::System(Instant::now()),
            (None, _) => {
                eprintln!("editroom-media: no usable audio output; using the system clock");
                MediaClock::System(Instant::now())
            }
        };
        let transport = TransportClock::new(media_clock);
        let ring = audio.as_ref().map(|output| Arc::clone(&output.ring));
        let (rate, channels, device_buffer) =
            audio.as_ref().map_or((48_000u32, 2u16, 512u64), |o| {
                (o.rate, o.channels, u64::from(o.device_buffer_frames))
            });
        let capacity = ring.as_ref().map_or(0, |ring| ring.capacity_frames()) as u64;
        // Keep device buffer + ~0.5 s ahead, capped at half the ring.
        let prefill = (device_buffer + rate as u64 / 2).min(capacity / 2);

        let shared = Arc::new(EngineShared {
            options,
            timeline: Mutex::new(Arc::new(timeline.clone())),
            epoch: AtomicU64::new(0),
            shutdown: AtomicBool::new(false),
            running: Arc::new(AtomicBool::new(false)),
            duration_us: AtomicU64::new(u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)),
            transport,
            pending_seek: Mutex::new(None),
            seek_gen: AtomicU64::new(0),
            video_wake: Mutex::new(()),
            video_wake_cvar: std::sync::Condvar::new(),
            frame_slot: Mutex::new(None),
            frame_revision: AtomicU64::new(0),
            ring,
            audio_rate: AtomicU64::new(u64::from(rate)),
            audio_channels: AtomicU64::new(u64::from(channels)),
            audio_prefill_frames: AtomicU64::new(prefill),
            audio_ended: Arc::new(AtomicBool::new(false)),
            stats: Mutex::new(StatsLog::new()),
            frames_decoded: AtomicU64::new(0),
            frames_shown: AtomicU64::new(0),
            frames_late: AtomicU64::new(0),
            audio_underruns: Arc::new(AtomicU64::new(0)),
            backend_report: Mutex::new(BackendReport {
                actual: options.backend,
                reason: None,
            }),
            threads_alive: AtomicU64::new(0),
        });

        // Build and start the stream first: if this fails, no worker thread
        // has been spawned yet and the error path leaves nothing behind.
        let stream = make_stream(&shared, audio.as_ref(), options.silent)?;
        let handles = spawn(Arc::clone(&shared));
        Ok(Player {
            inner: Arc::new(PlayerInner {
                shared,
                handles: Mutex::new(Some(handles)),
                stream: Mutex::new(stream),
            }),
        })
    }

    /// Hot-swaps the timeline. The position is kept when it is inside the
    /// new timeline and rewound to zero otherwise; playback continues
    /// without interruption (the workers rebuild and re-anchor).
    pub fn set_timeline(&self, timeline: &Timeline) -> Result<()> {
        let shared = &self.inner.shared;
        let duration = timeline.duration();
        let position = shared.position();
        {
            let mut slot = shared.timeline.lock().expect("timeline lock");
            *slot = Arc::new(timeline.clone());
        }
        shared.duration_us.store(
            u64::try_from(duration.as_micros()).unwrap_or(u64::MAX),
            Ordering::SeqCst,
        );
        if position > duration {
            shared.transport.jump_to(Duration::ZERO, &shared.running);
        }
        shared.epoch.fetch_add(1, Ordering::SeqCst);
        // Re-decode the frame at the (possibly moved) position and refill
        // the audio ring: both workers treat this like a seek.
        shared.request_seek(shared.position());
        Ok(())
    }

    /// Starts (or resumes) playback from the current position; at the end
    /// of the timeline it restarts from zero.
    pub fn play(&self) -> Result<()> {
        let shared = &self.inner.shared;
        let mut position = shared.position();
        let duration = shared.duration();
        shared.transport.clear_cap();
        if duration > Duration::ZERO && position >= duration {
            position = Duration::ZERO;
        }
        shared.transport.start_segment(position, &shared.running);
        shared.video_wake_cvar.notify_all();
        Ok(())
    }

    /// Stops playback, keeping the position.
    pub fn pause(&self) {
        self.inner
            .shared
            .transport
            .stop_segment(&self.inner.shared.running);
    }

    /// Pauses and returns to the start.
    pub fn stop(&self) {
        self.pause();
        self.seek(Duration::ZERO);
    }

    /// Jumps to `to` (clamped to `[0, duration]`). Requests are coalesced:
    /// while the decoder works, a newer seek replaces the older one.
    /// Paused, the frame at the new position is decoded and published;
    /// playing, playback continues from there.
    pub fn seek(&self, to: Duration) {
        let shared = &self.inner.shared;
        let to = to.min(shared.duration());
        shared.transport.clear_cap();
        shared.transport.jump_to(to, &shared.running);
        shared.request_seek(to);
    }

    /// The playhead position: the audio master clock while playing, the
    /// last position while paused.
    pub fn position(&self) -> Duration {
        self.inner.shared.position()
    }

    /// Whether the transport is actively playing.
    pub fn is_playing(&self) -> bool {
        self.inner.shared.running.load(Ordering::SeqCst)
    }

    /// The frame scheduled for the current playhead (`None` where no clip
    /// covers it — the UI draws black). Display orientation, BGRA8.
    pub fn frame(&self) -> Option<Arc<BgraFrame>> {
        self.inner
            .shared
            .frame_slot
            .lock()
            .expect("frame slot")
            .clone()
    }

    /// Increments whenever `frame()` would return a different picture;
    /// UIs redraw when it moves.
    pub fn frame_revision(&self) -> u64 {
        self.inner.shared.frame_revision.load(Ordering::SeqCst)
    }

    /// Playback quality counters (copies; cheap enough for a UI tick).
    pub fn stats(&self) -> PlayerStats {
        let shared = &self.inner.shared;
        let (p50, p95, max, samples) = match shared.stats.lock() {
            Ok(stats) => stats.percentiles(),
            Err(_) => (Duration::ZERO, Duration::ZERO, Duration::ZERO, 0),
        };
        PlayerStats {
            frames_decoded: shared.frames_decoded.load(Ordering::SeqCst),
            frames_shown: shared.frames_shown.load(Ordering::SeqCst),
            frames_late: shared.frames_late.load(Ordering::SeqCst),
            audio_underruns: shared.audio_underruns.load(Ordering::SeqCst),
            unsupported_clips: shared
                .stats
                .lock()
                .map(|stats| stats.unsupported_count())
                .unwrap_or(0),
            lateness_p50: p50,
            lateness_p95: p95,
            lateness_max: max,
            lateness_samples: samples,
        }
    }

    /// The video backend actually in use for the current clip.
    pub fn backend(&self) -> VideoBackend {
        self.inner
            .shared
            .backend_report
            .lock()
            .map(|report| report.actual)
            .unwrap_or(VideoBackend::Software)
    }

    /// Why the requested video backend is not in use, when it is not.
    pub fn fallback_reason(&self) -> Option<String> {
        self.inner
            .shared
            .backend_report
            .lock()
            .ok()
            .and_then(|report| report.reason.clone())
    }

    /// Deterministic teardown: stops the workers and the output stream
    /// without waiting for the last handle to drop. `Drop` calls it.
    pub fn shutdown(&self) {
        self.inner.shutdown_and_join();
    }
}

/// How long `PlayerInner::shutdown_and_join` waits for its workers before
/// letting a stuck one go (same budget as the editor's worker pool).
const SHUTDOWN_BUDGET: Duration = Duration::from_millis(1000);

impl PlayerInner {
    fn shutdown_and_join(&self) {
        let shared = &self.shared;
        shared.shutdown.store(true, Ordering::SeqCst);
        shared.video_wake_cvar.notify_all();
        // Wait for the workers to signal exit (they decrement threads_alive
        // as their last step), bounded so a worker stuck in a long decode
        // cannot hang shutdown.
        let deadline = Instant::now() + SHUTDOWN_BUDGET;
        while shared.threads_alive.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        if let Ok(mut handles) = self.handles.lock()
            && let Some(handles) = handles.take()
        {
            if shared.threads_alive.load(Ordering::SeqCst) == 0 {
                for handle in handles {
                    let _ = handle.join();
                }
            } else {
                eprintln!(
                    "editroom-media: {} playback worker(s) still busy at shutdown; they exit on their own",
                    shared.threads_alive.load(Ordering::SeqCst)
                );
                // Dropping the JoinHandles detaches them; the process does
                // not block on a decode that outlived the deadline.
            }
        }
    }
}

impl Drop for PlayerInner {
    fn drop(&mut self) {
        // Signal + join first: the workers' last loops must not race the
        // stream dropping. The stream field drops right after this body.
        self.shutdown_and_join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `PlayerOptions::default` is software, audible, with a provisional
    /// lead.
    #[test]
    fn player_options_defaults() {
        let options = PlayerOptions::default();
        assert_eq!(options.backend, VideoBackend::Software);
        assert!(!options.silent);
        assert_eq!(options.lead, Duration::from_millis(250));
    }

    /// A consumer pulling from an empty ring (the "renders faster than the
    /// renderer can fill" case) gets silence and one underrun event; in
    /// silent mode the same pull stays silent without counting.
    #[test]
    fn callback_counts_underruns_on_an_empty_ring() {
        let ring = Arc::new(RingBuffer::new(1024, 2));
        let state = CallbackState {
            ring: Arc::clone(&ring),
            clock: make_audio_clock(48_000, 512),
            running: Arc::new(AtomicBool::new(true)),
            ended: Arc::new(AtomicBool::new(false)),
            underruns: Arc::new(AtomicU64::new(0)),
            channels: 2,
            silent: false,
        };
        let mut data = vec![1.0_f32; 512 * 2];
        state.fill(&mut data);
        assert!(
            data.iter().all(|sample| *sample == 0.0),
            "underrun is silence"
        );
        assert_eq!(state.underruns.load(Ordering::SeqCst), 1);

        // Silent mode: zeros reach the device, the pipeline (and its
        // underrun counting) still runs, sharing the same counter.
        let silent_state = CallbackState {
            ring: state.ring.clone(),
            clock: state.clock.clone(),
            running: state.running.clone(),
            ended: state.ended.clone(),
            underruns: state.underruns.clone(),
            channels: 2,
            silent: true,
        };
        let mut data = vec![1.0_f32; 512 * 2];
        silent_state.fill(&mut data);
        assert!(data.iter().all(|sample| *sample == 0.0));
        // The ring was empty for both pulls: two events total.
        assert_eq!(silent_state.underruns.load(Ordering::SeqCst), 2);
    }

    /// A paused transport produces silence without clock anchoring or
    /// underrun counting.
    #[test]
    fn callback_is_silent_while_paused() {
        let ring = Arc::new(RingBuffer::new(1024, 2));
        ring.write(&[0.5_f32; 512 * 2]);
        let state = CallbackState {
            ring,
            clock: make_audio_clock(48_000, 512),
            running: Arc::new(AtomicBool::new(false)),
            ended: Arc::new(AtomicBool::new(false)),
            underruns: Arc::new(AtomicU64::new(0)),
            channels: 2,
            silent: false,
        };
        let mut data = vec![9.0_f32; 512 * 2];
        state.fill(&mut data);
        assert!(data.iter().all(|sample| *sample == 0.0));
        assert_eq!(state.underruns.load(Ordering::SeqCst), 0);
        assert_eq!(state.clock.heard_seconds(Instant::now()), 0.0);
    }

    /// A failing output-stream build returns an error before any worker
    /// thread is spawned: the old open() spawned both workers first and leaked
    /// them on this path (every retry leaked two more).
    #[test]
    fn a_failed_open_spawns_no_worker_threads() {
        let timeline = Timeline::default();
        let seen: Arc<Mutex<Option<Arc<EngineShared>>>> = Arc::new(Mutex::new(None));
        let seen_in = Arc::clone(&seen);
        let result = Player::open_with(
            &timeline,
            PlayerOptions {
                silent: true,
                ..Default::default()
            },
            move |shared, _audio, _silent| {
                *seen_in.lock().expect("seen lock") = Some(Arc::clone(shared));
                Err(crate::error::Error::Audio(
                    "simulated stream failure".into(),
                ))
            },
        );
        assert!(result.is_err(), "the failure is reported");
        let shared = seen
            .lock()
            .expect("seen lock")
            .clone()
            .expect("the hook saw the shared state");
        assert_eq!(
            shared.threads_alive.load(Ordering::SeqCst),
            0,
            "no worker was spawned before the stream was built"
        );
        assert!(
            !shared.shutdown.load(Ordering::SeqCst),
            "the shared state was simply dropped, not left to a worker"
        );
    }

    /// Dropping the last handle joins the worker threads within a second
    /// (the deterministic-teardown contract).
    #[test]
    fn dropping_the_last_handle_joins_the_workers() {
        let timeline = Timeline::default();
        let player = Player::open(
            &timeline,
            PlayerOptions {
                silent: true,
                ..Default::default()
            },
        )
        .expect("player on an empty timeline");
        let shared = Arc::clone(&player.inner.shared);
        drop(player);
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if shared.threads_alive.load(Ordering::SeqCst) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            shared.threads_alive.load(Ordering::SeqCst),
            0,
            "worker threads must exit within a second of the drop"
        );
    }
}

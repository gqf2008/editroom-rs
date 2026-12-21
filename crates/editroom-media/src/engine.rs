//! The playback engine's shared state and its two worker threads: the
//! audio render loop (decode, resample, mix into the ring) and the video
//! loop (decode ahead by the lead, present at the clock's pace). The
//! cpal output callback (in `player.rs`) is the third participant and
//! touches only atomics and the ring.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::audio::WindowAudioReader;
use crate::clock::TransportClock;
use crate::frame::BgraFrame;
use crate::mix::mix_segment;
use crate::pool::FramePool;
use crate::ring::RingBuffer;
use crate::timeline::Timeline;
use crate::video::VideoBackend;

/// Lateness samples kept for the p50/p95/max; a ring of the most recent
/// measurements (4K publishes at most a few hundred per run in tests).
const LATENESS_SAMPLES: usize = 4096;
/// One decoded frame block in the audio mix loop (20 ms at 48 kHz).
const AUDIO_BLOCK_FRAMES: usize = 960;
/// Decode-ahead queue bounds: frames and bytes (a 4K BGRA frame is 33 MB).
const VIDEO_QUEUE_MAX: usize = 18;
const VIDEO_QUEUE_BYTES: usize = 640 * 1024 * 1024;
/// How far ahead of the clock the video decode horizon reaches.
const VIDEO_DECODE_AHEAD_DEFAULT: Duration = Duration::from_millis(250);
/// Prepare the next clip's decoder this long before the boundary.
const NEXT_CLIP_PREPARE: Duration = Duration::from_secs(1);

pub(crate) struct EngineShared {
    pub options: crate::player::PlayerOptions,
    pub timeline: Mutex<Arc<Timeline>>,
    pub epoch: AtomicU64,
    pub shutdown: AtomicBool,
    /// Shared with the cpal callback (clone), which stops anchoring the
    /// clock and goes silent when this is false.
    pub running: Arc<AtomicBool>,
    /// Timeline duration, microseconds (updated on `set_timeline`).
    pub duration_us: AtomicU64,
    pub transport: TransportClock,

    /// Coalesced seeks: the latest request wins; workers drain it.
    pub pending_seek: Mutex<Option<u64>>,
    /// Bumped on every seek; the audio loop notices without a condvar.
    pub seek_gen: AtomicU64,

    pub video_wake: Mutex<()>,
    pub video_wake_cvar: Condvar,

    pub frame_slot: Mutex<Option<Arc<BgraFrame>>>,
    pub frame_revision: AtomicU64,

    /// Present when the audio output stream exists (audio clock mode).
    pub ring: Option<Arc<RingBuffer>>,
    pub audio_rate: AtomicU64,
    pub audio_channels: AtomicU64,
    pub audio_prefill_frames: AtomicU64,
    /// Set by the render thread once the fill position reaches the end of
    /// the timeline; the callback stops counting underruns then. Cloned
    /// into the callback.
    pub audio_ended: Arc<AtomicBool>,

    pub stats: Mutex<StatsLog>,
    pub frames_decoded: AtomicU64,
    pub frames_shown: AtomicU64,
    pub frames_late: AtomicU64,
    /// Cloned into the callback, which is what increments it.
    pub audio_underruns: Arc<AtomicU64>,

    pub backend_report: Mutex<BackendReport>,
    /// Test hook: how many worker threads are currently alive.
    pub threads_alive: AtomicU64,
}

/// Lateness reservoir plus the set of clips already reported unsupported.
pub(crate) struct StatsLog {
    lateness_nanos: Vec<u64>,
    unsupported: std::collections::HashSet<String>,
}

impl StatsLog {
    pub(crate) fn new() -> StatsLog {
        StatsLog {
            lateness_nanos: Vec::with_capacity(LATENESS_SAMPLES),
            unsupported: std::collections::HashSet::new(),
        }
    }

    fn record_lateness(&mut self, nanos: u64) {
        if self.lateness_nanos.len() >= LATENESS_SAMPLES {
            let shift = LATENESS_SAMPLES / 4;
            self.lateness_nanos.drain(..shift);
        }
        self.lateness_nanos.push(nanos);
    }

    /// Records a clip id; returns true when it was not counted before.
    fn record_unsupported(&mut self, id: &str) -> bool {
        self.unsupported.insert(id.to_owned())
    }

    /// How many distinct clips were reported unsupported.
    pub(crate) fn unsupported_count(&self) -> u64 {
        self.unsupported.len() as u64
    }

    /// (p50, p95, max, sample count) over the recorded lateness.
    pub(crate) fn percentiles(&self) -> (Duration, Duration, Duration, u64) {
        if self.lateness_nanos.is_empty() {
            return (Duration::ZERO, Duration::ZERO, Duration::ZERO, 0);
        }
        let mut samples = self.lateness_nanos.clone();
        samples.sort_unstable();
        let pick = |quantile: f64| -> Duration {
            let index = ((samples.len() as f64 * quantile) as usize).clamp(1, samples.len()) - 1;
            Duration::from_nanos(samples[index])
        };
        let max = Duration::from_nanos(samples[samples.len() - 1]);
        (pick(0.50), pick(0.95), max, samples.len() as u64)
    }
}

/// What the player reports about the video backend actually in use.
pub(crate) struct BackendReport {
    pub actual: VideoBackend,
    pub reason: Option<String>,
}

impl EngineShared {
    pub fn duration(&self) -> Duration {
        Duration::from_micros(self.duration_us.load(Ordering::SeqCst))
    }

    pub fn position(&self) -> Duration {
        self.transport.position(&self.running)
    }

    /// Accepts a seek request; the latest wins. Called from any thread.
    pub fn request_seek(&self, to: Duration) {
        let micros = u64::try_from(to.as_micros())
            .unwrap_or(u64::MAX)
            .min(self.duration_us.load(Ordering::SeqCst));
        *self.pending_seek.lock().expect("seek lock") = Some(micros);
        self.seek_gen.fetch_add(1, Ordering::SeqCst);
        self.video_wake_cvar.notify_all();
    }

    /// Records lateness for one published frame.
    pub fn record_lateness(&self, lateness: Duration) {
        if let Ok(mut stats) = self.stats.lock() {
            stats.record_lateness(lateness.as_nanos() as u64);
        }
    }

    /// Records an unsupported clip once; returns true when new.
    pub fn record_unsupported(&self, id: &str) -> bool {
        match self.stats.lock() {
            Ok(mut stats) => stats.record_unsupported(id),
            Err(_) => false,
        }
    }

    /// Publishes the frame for the current moment (or clears the slot for
    /// a gap). Bumps the revision whenever what `frame()` returns changes.
    /// Returns the frame's lateness when one was published.
    pub fn publish(
        &self,
        frame: Option<Arc<BgraFrame>>,
        now: Duration,
        pts: Option<Duration>,
    ) -> Option<Duration> {
        {
            let mut slot = self.frame_slot.lock().expect("frame slot");
            let changed = match (&*slot, &frame) {
                (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
                (None, None) => false,
                _ => true,
            };
            if changed {
                self.frame_revision.fetch_add(1, Ordering::SeqCst);
            }
            *slot = frame;
        }
        if let Some(pts) = pts {
            self.frames_shown.fetch_add(1, Ordering::SeqCst);
            let lateness = now.saturating_sub(pts);
            self.record_lateness(lateness);
            return Some(lateness);
        }
        None
    }
}

/// One queued presentation slot: a timeline timestamp and the frame that
/// covers it (`None` when no clip covers it — the UI shows black).
struct QueueEntry {
    pts_us: u64,
    frame: Option<Arc<BgraFrame>>,
    bytes: usize,
}

/// The video loop's working state: decoders for the current and next clip,
/// the decode-ahead queue, and the frame pool.
struct VideoCursor {
    shared: Arc<EngineShared>,
    pool: FramePool,
    queue: VecDeque<QueueEntry>,
    queue_bytes: usize,
    /// Recently presented frames we still hold a handle to: when the UI
    /// drops its reference, `try_unwrap` succeeds and the buffer returns
    /// to the pool.
    retired: Vec<Arc<BgraFrame>>,
    pool_dims: (u32, u32),
    epoch_seen: u64,
    /// Timeline microseconds the decode horizon has reached.
    decode_frontier_us: Option<u64>,
    current: Option<ActiveDecoder>,
    upcoming: Option<ActiveDecoder>,
    /// The seek target awaiting processing (paused publishes it directly).
    seek_target_us: Option<u64>,
    fps: f64,
}

struct ActiveDecoder {
    clip_index: usize,
    clip: crate::timeline::TimelineClip,
    decoder: VideoDecoder,
    eof: bool,
}

use crate::video::VideoDecoder;

fn video_clip_at(
    timeline: &Timeline,
    t_us: u64,
) -> Option<(usize, &crate::timeline::TimelineClip)> {
    let mut found = None;
    for (index, clip) in timeline.video.iter().enumerate() {
        let start = micros_of(clip.start);
        let end = start.saturating_add(micros_of(clip.duration));
        if start <= t_us && t_us < end {
            found = Some((index, clip)); // later entries are on top
        }
    }
    found
}

fn micros_of(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

impl VideoCursor {
    fn new(shared: Arc<EngineShared>) -> VideoCursor {
        let fps = {
            let timeline = shared.timeline.lock().expect("timeline lock").clone();
            let fps = timeline.fps;
            if fps > 0.0 { fps } else { 30.0 }
        };
        VideoCursor {
            shared,
            pool: FramePool::new(4),
            queue: VecDeque::new(),
            queue_bytes: 0,
            retired: Vec::new(),
            pool_dims: (0, 0),
            epoch_seen: 0,
            decode_frontier_us: None,
            current: None,
            upcoming: None,
            seek_target_us: None,
            fps,
        }
    }

    fn frame_step_us(&self) -> u64 {
        (1_000_000.0 / self.fps).round() as u64
    }

    fn flush_queue(&mut self) {
        while let Some(entry) = self.queue.pop_front() {
            if let Some(frame) = entry.frame {
                // Buffers still solely owned by the queue go back to the
                // pool; published frames belong to the UI now.
                if let Ok(frame) = Arc::try_unwrap(frame) {
                    self.pool.put(frame.width, frame.height, frame.data);
                }
            }
            self.queue_bytes = self.queue_bytes.saturating_sub(entry.bytes);
        }
        self.queue_bytes = 0;
        self.queue.clear();
        self.decode_frontier_us = None;
    }

    /// Drops decoders and the queue (epoch change or seek reposition).
    fn rebuild(&mut self) {
        // Drop the decoders first: a decoder's `shown` cache holds the
        // newest decoded frame, so the queue can only return that frame's
        // buffer to the pool once nothing else references it.
        self.current = None;
        self.upcoming = None;
        self.flush_queue();
    }

    /// Processes one iteration: seeks, timeline swaps, presentation,
    /// decode-ahead, end-of-timeline.
    fn step(&mut self) {
        if self.epoch_seen != self.shared.epoch.load(Ordering::SeqCst) {
            self.epoch_seen = self.shared.epoch.load(Ordering::SeqCst);
            self.fps = {
                let timeline = self.shared.timeline.lock().expect("timeline lock").clone();
                if timeline.fps > 0.0 {
                    timeline.fps
                } else {
                    30.0
                }
            };
            self.rebuild();
            // Restart the frontier at the current position so the picture
            // re-anchors where the transport is.
            self.seek_target_us = Some(micros_of(self.shared.position()));
        }

        if let Some(target) = self.shared.pending_seek.lock().expect("seek lock").take() {
            self.seek_target_us = Some(target);
        }

        let running = self.shared.running.load(Ordering::SeqCst);

        if let Some(target) = self.seek_target_us.take() {
            self.rebuild();
            if !running {
                // Paused: decode exactly the frame that covers the target
                // and publish it right away.
                self.decode_frontier_us = Some(target);
                let entry = self.decode_exact_frame(target);
                let now = self.shared.position();
                match entry {
                    Some((pts, frame)) => {
                        self.shared
                            .publish(Some(frame), now, Some(Duration::from_micros(pts)));
                        self.decode_frontier_us = Some(pts.saturating_add(self.frame_step_us()));
                    }
                    None => {
                        self.shared.publish(None, now, None);
                        self.decode_frontier_us = Some(target.saturating_add(self.frame_step_us()));
                    }
                }
            } else {
                self.decode_frontier_us = Some(target);
            }
        }

        let now_us = micros_of(self.shared.position());
        self.present(now_us);

        if running {
            self.decode_ahead(now_us);
            // End of the timeline: stop at the end exactly.
            let duration = self.shared.duration_us.load(Ordering::SeqCst);
            if duration > 0 && now_us >= duration.saturating_sub(self.frame_step_us() / 2) {
                self.shared.running.store(false, Ordering::SeqCst);
                self.shared.transport.stop_segment(&self.shared.running);
                self.shared
                    .transport
                    .jump_to(Duration::from_micros(duration), &self.shared.running);
                // Freeze the reported position at exactly the end: the
                // clock extrapolates a few milliseconds past the stop.
                self.shared
                    .transport
                    .set_cap(Duration::from_micros(duration));
            }
        }
    }

    /// Presents every queued frame whose time has come.
    fn present(&mut self, now_us: u64) {
        let now = Duration::from_micros(now_us);
        while let Some(front) = self.queue.front() {
            if front.pts_us > now_us {
                break;
            }
            let entry = self.queue.pop_front().expect("front just checked");
            self.queue_bytes = self.queue_bytes.saturating_sub(entry.bytes);
            if let Some(frame) = &entry.frame {
                // The Arc clone hands the buffer to the UI; we keep one
                // reference briefly so the buffer recycles once the UI
                // drops it.
                let lateness = self.shared.publish(
                    Some(Arc::clone(frame)),
                    now,
                    Some(Duration::from_micros(entry.pts_us)),
                );
                // A frame more than one slot behind the clock means its
                // slot genuinely passed without it (the picture stayed on
                // the previous frame).
                if lateness.is_some_and(|late| late > Duration::from_micros(self.frame_step_us())) {
                    self.shared.frames_late.fetch_add(1, Ordering::SeqCst);
                }
                self.remember_presented(frame);
            } else {
                self.shared.publish(None, now, None);
            }
        }
        if self.queue.is_empty() && self.shared.running.load(Ordering::SeqCst) {
            // Frames the clock has already passed but nothing decoded for:
            // count the missed slots so the statistic stays honest.
            let step = self.frame_step_us();
            if let Some(frontier) = self.decode_frontier_us {
                let mut missed = frontier;
                let mut counted = 0u64;
                while missed + step <= now_us {
                    missed += step;
                    counted += 1;
                }
                if counted > 0 {
                    self.shared.frames_late.fetch_add(counted, Ordering::SeqCst);
                    self.decode_frontier_us = Some(missed);
                }
            }
        }
    }

    /// Decodes ahead until the horizon (`now + lead`) or the queue bounds.
    fn decode_ahead(&mut self, now_us: u64) {
        let lead = if self.shared.options.lead.is_zero() {
            VIDEO_DECODE_AHEAD_DEFAULT
        } else {
            self.shared.options.lead
        };
        let horizon_us = now_us.saturating_add(micros_of(lead));
        let step = self.frame_step_us();
        let mut guard = 0usize;
        while guard < 1000 {
            guard += 1;
            if self.shared.shutdown.load(Ordering::SeqCst) {
                return;
            }
            // A newer seek supersedes everything decoded so far.
            if self
                .shared
                .pending_seek
                .lock()
                .expect("seek lock")
                .is_some()
            {
                return;
            }
            let frontier = self.decode_frontier_us.unwrap_or(now_us);
            if frontier >= horizon_us
                || self.queue.len() >= VIDEO_QUEUE_MAX
                || self.queue_bytes >= VIDEO_QUEUE_BYTES
            {
                return;
            }
            let decode_t = frontier.max(now_us);
            let timeline = self.shared.timeline.lock().expect("timeline lock").clone();
            let duration = timeline.duration();
            if Duration::from_micros(decode_t) >= duration {
                return;
            }
            match video_clip_at(&timeline, decode_t) {
                None => {
                    self.queue_hole(decode_t);
                    self.decode_frontier_us = Some(decode_t + step);
                }
                Some((index, clip)) => {
                    if clip.speed != 1.0 {
                        if self.shared.record_unsupported(&clip.id) {
                            eprintln!(
                                "editroom-media: clip {:?} has speed {}; not played this step",
                                clip.id, clip.speed
                            );
                        }
                        self.queue_hole(decode_t);
                        self.decode_frontier_us = Some(decode_t + step);
                        continue;
                    }
                    match self.ensure_decoder(index, clip, decode_t) {
                        Ok(decoder_active) => {
                            if !decoder_active {
                                return; // prepare took too long this iteration
                            }
                            let buffer = {
                                let (w, h) = self.pool_dims;
                                self.pool.take(w, h)
                            };
                            match self
                                .current
                                .as_mut()
                                .expect("decoder")
                                .decoder
                                .next_frame_into(buffer)
                            {
                                Ok((Some(frame), _returned)) => {
                                    self.shared.frames_decoded.fetch_add(1, Ordering::SeqCst);
                                    let pts = clip.start.saturating_add(
                                        frame.pts.saturating_sub(clip.source_start),
                                    );
                                    let pts_us = micros_of(pts);
                                    if pts_us + step / 2 < decode_t {
                                        // The seek landed on a keyframe before
                                        // the decode time; skip frames already
                                        // behind the frontier (bounded by the
                                        // loop guard). The decoder's `shown`
                                        // cache holds this very frame, so let
                                        // it go first: the buffer then returns
                                        // to the pool for the next frame
                                        // instead of a fresh one being
                                        // allocated for every skipped frame.
                                        self.current
                                            .as_mut()
                                            .expect("decoder")
                                            .decoder
                                            .forget_shown();
                                        if let Ok(frame) = Arc::try_unwrap(frame) {
                                            self.pool.put(frame.width, frame.height, frame.data);
                                        }
                                        continue;
                                    }
                                    self.pool_dims = (frame.width, frame.height);
                                    let bytes = frame.data.len();
                                    self.queue.push_back(QueueEntry {
                                        pts_us,
                                        frame: Some(frame),
                                        bytes,
                                    });
                                    self.queue_bytes += bytes;
                                    self.decode_frontier_us = Some(pts_us.saturating_add(step));
                                }
                                Ok((None, returned)) => {
                                    // Keep the pooled buffer for next time.
                                    self.pool.put(self.pool_dims.0, self.pool_dims.1, returned);
                                    // End of the clip: adopt the prepared
                                    // next decoder or step past the clip.
                                    let adopted = self.adopt_upcoming_or_step(decode_t);
                                    if !adopted {
                                        self.decode_frontier_us = Some(
                                            micros_of(clip.start.saturating_add(clip.duration))
                                                + step,
                                        );
                                    }
                                }
                                Err(error) => {
                                    eprintln!("editroom-media: decode error: {error}");
                                    self.queue_hole(decode_t);
                                    self.decode_frontier_us = Some(decode_t + step);
                                    self.current = None; // rebuild next time
                                }
                            }
                        }
                        Err(why) => {
                            eprintln!("editroom-media: opening decoder failed: {why}");
                            self.queue_hole(decode_t);
                            self.decode_frontier_us = Some(decode_t + step);
                            self.current = None;
                        }
                    }
                }
            }
        }
    }

    /// Returns a frame's buffer to the pool when nothing else holds the
    /// frame; otherwise drops our handle entirely (the UI owns it now).
    /// Takes the handle by value: `try_unwrap` only succeeds on the last
    /// reference, so the handle itself must be the one unwrapped.
    fn retire_buffer(&mut self, frame: Arc<BgraFrame>) {
        if let Ok(frame) = Arc::try_unwrap(frame) {
            self.pool.put(frame.width, frame.height, frame.data);
        }
    }

    /// Keeps at most a few presented frames alive so their buffers can be
    /// recycled once the UI lets go.
    fn remember_presented(&mut self, frame: &Arc<BgraFrame>) {
        self.retired.push(Arc::clone(frame));
        while self.retired.len() > 3 {
            let old = self.retired.remove(0);
            self.retire_buffer(old);
        }
    }

    fn queue_hole(&mut self, pts_us: u64) {
        self.queue.push_back(QueueEntry {
            pts_us,
            frame: None,
            bytes: 0,
        });
    }

    /// Makes sure `self.current` decodes `clip`; prepares `self.upcoming`
    /// about a second before the boundary. Returns false when the caller
    /// should come back next iteration.
    fn ensure_decoder(
        &mut self,
        index: usize,
        clip: &crate::timeline::TimelineClip,
        decode_t_us: u64,
    ) -> Result<bool, String> {
        if self
            .current
            .as_ref()
            .is_some_and(|active| active.clip_index == index)
        {
            return Ok(true);
        }
        // Boundary nearby: open the next clip's decoder early and position
        // it, so the switch itself is cheap.
        let clip_end_us = micros_of(clip.start.saturating_add(clip.duration));
        let near_end = clip_end_us.saturating_sub(decode_t_us) <= micros_of(NEXT_CLIP_PREPARE);
        if near_end {
            let timeline = self.shared.timeline.lock().expect("timeline lock").clone();
            let next = timeline
                .video
                .iter()
                .enumerate()
                .find(|(i, c)| *i != index && micros_of(c.start) >= clip_end_us);
            let already_prepared = self
                .upcoming
                .as_ref()
                .is_some_and(|u| next.as_ref().is_some_and(|(i, _)| u.clip_index == *i));
            if let Some((next_index, next_clip)) = next
                && !already_prepared
            {
                let mut decoder = VideoDecoder::open(&next_clip.path, self.shared.options.backend)
                    .map_err(|error| error.to_string())?;
                decoder
                    .seek(next_clip.source_start)
                    .map_err(|error| error.to_string())?;
                self.upcoming = Some(ActiveDecoder {
                    clip_index: next_index,
                    clip: next_clip.clone(),
                    decoder,
                    eof: false,
                });
            }
        }
        // A prepared upcoming decoder for a different clip is stale.
        if let Some(upcoming) = self
            .upcoming
            .as_ref()
            .filter(|upcoming| upcoming.clip_index == index)
        {
            let index = upcoming.clip_index;
            let adopted = self.upcoming.take();
            if let Some(mut active) = adopted {
                active.clip_index = index;
                active.eof = false;
                self.current = Some(active);
                return Ok(true);
            }
        }
        // Open fresh for this clip, positioned near the decode time (the
        // decode loop skips frames that are already past).
        let source_target = clip
            .source_start
            .saturating_add(Duration::from_micros(decode_t_us).saturating_sub(clip.start));
        let mut decoder = VideoDecoder::open(&clip.path, self.shared.options.backend)
            .map_err(|error| error.to_string())?;
        decoder
            .seek(source_target)
            .map_err(|error| error.to_string())?;
        self.current = Some(ActiveDecoder {
            clip_index: index,
            clip: clip.clone(),
            decoder,
            eof: false,
        });
        self.report_backend();
        Ok(true)
    }

    fn adopt_upcoming_or_step(&mut self, decode_t_us: u64) -> bool {
        if let Some(upcoming) = self.upcoming.take() {
            let upcoming_start_us = micros_of(upcoming.clip.start);
            if decode_t_us + self.frame_step_us() * 4 >= upcoming_start_us {
                self.current = Some(upcoming);
                self.current.as_mut().expect("adopted").eof = false;
                return true;
            }
        }
        false
    }

    /// One exact frame for paused seeking. Keeps the decoder (parked at
    /// the next frame) as the current decoder so a following `play`
    /// continues without re-decoding the keyframe range.
    fn decode_exact_frame(&mut self, target_us: u64) -> Option<(u64, Arc<BgraFrame>)> {
        let timeline = self.shared.timeline.lock().expect("timeline lock").clone();
        let (index, clip) = video_clip_at(&timeline, target_us)?;
        if clip.speed != 1.0 {
            if self.shared.record_unsupported(&clip.id) {
                eprintln!(
                    "editroom-media: clip {:?} has speed {}; not played this step",
                    clip.id, clip.speed
                );
            }
            return None;
        }
        let source_target = clip
            .source_start
            .saturating_add(Duration::from_micros(target_us).saturating_sub(clip.start));
        let mut decoder = VideoDecoder::open(&clip.path, self.shared.options.backend).ok()?;
        let frame = decoder.frame_at(source_target).ok()?;
        self.shared.frames_decoded.fetch_add(1, Ordering::SeqCst);
        self.current = Some(ActiveDecoder {
            clip_index: index,
            clip: clip.clone(),
            decoder,
            eof: false,
        });
        self.report_backend();
        let pts_us = micros_of(clip.start)
            .saturating_add(micros_of(frame.pts).saturating_sub(micros_of(clip.source_start)));
        Some((pts_us, Arc::new(frame)))
    }

    fn report_backend(&self) {
        let decoder = self
            .current
            .as_ref()
            .map(|active| active.decoder.clone_report());
        if let Ok(mut report) = self.shared.backend_report.lock()
            && let Some((actual, reason)) = decoder
        {
            report.actual = actual;
            report.reason = reason;
        }
    }
}

/// Clones out the decoder's backend report without exposing the decoder.
trait CloneReport {
    fn clone_report(&self) -> (VideoBackend, Option<String>);
}

impl CloneReport for VideoDecoder {
    fn clone_report(&self) -> (VideoBackend, Option<String>) {
        (self.backend(), self.fallback_reason().map(str::to_owned))
    }
}

/// The audio render loop: decodes, resamples and mixes the timeline's
/// audible audio ahead into the ring, `prefill` frames beyond the device's
/// consumption point, then keeps ~0.75 s ahead while playing.
pub(crate) fn audio_loop(shared: Arc<EngineShared>) {
    shared.threads_alive.fetch_add(1, Ordering::SeqCst);
    let Some(ring) = shared.ring.clone() else {
        shared.threads_alive.fetch_sub(1, Ordering::SeqCst);
        return; // system-clock mode: no audio pipeline
    };
    let rate = shared.audio_rate.load(Ordering::SeqCst).max(1) as u32;
    let channels = shared.audio_channels.load(Ordering::SeqCst).max(1) as usize;
    let capacity = ring.capacity_frames();
    let prefill = shared
        .audio_prefill_frames
        .load(Ordering::SeqCst)
        .min((capacity.saturating_sub(AUDIO_BLOCK_FRAMES * 2)) as u64);

    let mut readers: HashMap<String, WindowAudioReader> = HashMap::new();
    let mut frames_written: u64 = 0;
    let mut anchor_us: u64 = 0;
    let mut seen_seek_gen = shared.seek_gen.load(Ordering::SeqCst);
    let mut seen_epoch = shared.epoch.load(Ordering::SeqCst);

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        // Seek or timeline swap: drop the buffered audio, re-anchor.
        if shared.seek_gen.load(Ordering::SeqCst) != seen_seek_gen
            || shared.epoch.load(Ordering::SeqCst) != seen_epoch
        {
            seen_seek_gen = shared.seek_gen.load(Ordering::SeqCst);
            seen_epoch = shared.epoch.load(Ordering::SeqCst);
            ring.clear();
            frames_written = 0;
            anchor_us = micros_of(shared.position());
            readers.clear();
        }

        if !shared.running.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }

        let high_water = prefill.min((capacity / 2) as u64);
        while ring.available() < high_water as usize && ring.space() >= AUDIO_BLOCK_FRAMES {
            if shared.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let media_from_us =
                anchor_us.saturating_add(frames_written * 1_000_000 / u64::from(rate.max(1)));
            let timeline = shared.timeline.lock().expect("timeline lock").clone();
            let duration = shared.duration_us.load(Ordering::SeqCst);
            if media_from_us >= duration {
                shared.audio_ended.store(true, Ordering::SeqCst);
                break;
            }
            let (mixed, unsupported) = mix_segment(
                &timeline,
                Duration::from_micros(media_from_us),
                AUDIO_BLOCK_FRAMES,
                rate,
                channels,
                |clip, from, to| match readers.get_mut(&clip.id) {
                    Some(reader) => reader.read_window(from, to),
                    None => {
                        let opened = WindowAudioReader::open(
                            &clip.path,
                            rate,
                            u16::try_from(channels).unwrap_or(2),
                        );
                        match opened {
                            Ok(mut reader) => {
                                let samples = reader.read_window(from, to);
                                readers.insert(clip.id.clone(), reader);
                                samples
                            }
                            Err(error) => {
                                eprintln!(
                                    "editroom-media: audio clip {:?} failed to open: {error}",
                                    clip.path
                                );
                                vec![
                                    0.0;
                                    (crate::mix::frames_between(from, to, rate).max(0) as usize)
                                        * channels
                                ]
                            }
                        }
                    }
                },
            );
            for id in unsupported {
                shared.record_unsupported(&id);
            }
            // Push the block, retrying while the callback drains.
            let mut written_frames = 0usize;
            while written_frames < AUDIO_BLOCK_FRAMES {
                if shared.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let start = written_frames * channels;
                let end = (written_frames + AUDIO_BLOCK_FRAMES) * channels;
                let pushed = ring.write(&mixed[start..end]);
                written_frames += pushed;
                if written_frames < AUDIO_BLOCK_FRAMES {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            if written_frames < AUDIO_BLOCK_FRAMES {
                break;
            }
            frames_written += AUDIO_BLOCK_FRAMES as u64;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    shared.threads_alive.fetch_sub(1, Ordering::SeqCst);
}

/// The video loop: wakes at presentation deadlines and on commands.
pub(crate) fn video_loop(shared: Arc<EngineShared>) {
    shared.threads_alive.fetch_add(1, Ordering::SeqCst);
    let mut cursor = VideoCursor::new(Arc::clone(&shared));
    let mut guard = shared.video_wake.lock().expect("video wake lock");
    while !shared.shutdown.load(Ordering::SeqCst) {
        drop(guard);
        cursor.step();
        guard = shared.video_wake.lock().expect("video wake lock");
        // Wake when the next queued frame comes due (or every 20 ms).
        let now_us = micros_of(shared.position());
        let next_due = cursor
            .queue
            .front()
            .map(|entry| entry.pts_us)
            .unwrap_or(now_us);
        // The wait must be shorter than a frame slot: this same thread
        // publishes, so a long wait would throttle the display rate to the
        // wake rate. 5 ms keeps well under a 16.7 ms slot at negligible
        // CPU cost.
        let wait = Duration::from_micros(next_due.saturating_sub(now_us))
            .min(Duration::from_millis(5))
            .max(Duration::from_millis(1));
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        let (guard2, _timeout) = shared
            .video_wake_cvar
            .wait_timeout(guard, wait)
            .expect("video wake poisoned");
        guard = guard2;
    }
    shared.threads_alive.fetch_sub(1, Ordering::SeqCst);
}

/// Spawns both worker threads; handles come back for the owner to join.
pub(crate) fn spawn(shared: Arc<EngineShared>) -> Vec<JoinHandle<()>> {
    let audio_shared = Arc::clone(&shared);
    let video_shared = Arc::clone(&shared);
    vec![
        std::thread::Builder::new()
            .name("editroom-audio-render".into())
            .spawn(move || audio_loop(audio_shared))
            .expect("audio render thread"),
        std::thread::Builder::new()
            .name("editroom-video".into())
            .spawn(move || video_loop(video_shared))
            .expect("video thread"),
    ]
}

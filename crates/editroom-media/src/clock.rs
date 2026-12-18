//! The playback clock: sound is the master clock, the system clock is the
//! fallback. Ported from the P0 audio spike (`spikes/b-audio-sync/src/
//! audio.rs`), trimmed to what the player needs and extended with the
//! transport the player drives it with.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Frames the device adds between "handed to cpal" and "audible".
#[derive(Clone, Copy, Debug)]
pub(crate) struct Latency {
    /// Frames per I/O cycle.
    pub(crate) buffer_frames: u32,
    pub(crate) device_frames: u32,
    pub(crate) safety_frames: u32,
}

impl Latency {
    fn total_frames(&self) -> u32 {
        self.buffer_frames + self.device_frames + self.safety_frames
    }
}

/// The audio clock (Spike B model): the output callback counts the frames
/// it hands to the device and stamps the moment it ran; any thread can ask
/// what the device is hearing at an instant.
///
/// ```text
/// submitted(X) = frames_after_last_callback + (X - last_callback) * rate
/// heard(X)     = submitted(X) - buffer_frames - device_latency - safety_offset
/// ```
///
/// Between callbacks the position is extrapolated at the nominal rate, so
/// a device clock that runs fast or slow cannot accumulate drift here:
/// every callback re-anchors to what the device actually consumed.
pub(crate) struct Clock {
    /// Frames handed to the device so far (only while `running`).
    submitted: AtomicU64,
    /// Nanoseconds since `origin` when the last callback started. Written
    /// after `submitted`, so a reader that sees it unchanged before and
    /// after reading `submitted` has a consistent pair.
    last_callback_nanos: AtomicU64,
    /// Frames between "submitted" and "audible", times 1000.
    latency_milliframes: AtomicU64,
    origin: Instant,
    pub(crate) rate: u32,
}

impl Clock {
    fn new(rate: u32, latency_frames: f64) -> Arc<Clock> {
        Arc::new(Clock {
            submitted: AtomicU64::new(0),
            last_callback_nanos: AtomicU64::new(0),
            latency_milliframes: AtomicU64::new((latency_frames * 1000.0) as u64),
            origin: Instant::now(),
            rate,
        })
    }

    fn nanos(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.origin).as_nanos()).unwrap_or(u64::MAX)
    }

    /// Called by the output callback before it writes `frames`.
    pub(crate) fn on_callback(&self, frames: u64) {
        let now = Instant::now();
        self.submitted.fetch_add(frames, Ordering::SeqCst);
        self.last_callback_nanos
            .store(self.nanos(now), Ordering::SeqCst);
    }

    /// Media seconds the device is playing at `at`, since the stream began.
    pub(crate) fn heard_seconds(&self, at: Instant) -> f64 {
        let at_nanos = self.nanos(at);
        // Re-read the pair until it is consistent (the callback updates
        // `submitted` then `last_callback_nanos`).
        loop {
            let before = self.last_callback_nanos.load(Ordering::SeqCst);
            let submitted = self.submitted.load(Ordering::SeqCst);
            if before == self.last_callback_nanos.load(Ordering::SeqCst) {
                if before == 0 {
                    return 0.0;
                }
                let since_secs = at_nanos.saturating_sub(before) as f64 / 1e9;
                let rate = f64::from(self.rate);
                let submitted = submitted as f64 + since_secs * rate;
                let latency = self.latency_milliframes.load(Ordering::Relaxed) as f64 / 1000.0;
                return ((submitted - latency) / rate).max(0.0);
            }
        }
    }
}

/// Which clock drives the picture when there is no audio stream.
pub(crate) enum MediaClock {
    Audio(Arc<Clock>),
    /// Wall clock since `open`; used when no output stream could be built.
    System(Instant),
}

impl MediaClock {
    /// Media seconds consumed since the play segment began (see
    /// `TransportClock` for how the transport anchors it).
    pub(crate) fn heard_seconds(&self, at: Instant) -> f64 {
        match self {
            MediaClock::Audio(clock) => clock.heard_seconds(at),
            MediaClock::System(origin) => at.saturating_duration_since(*origin).as_secs_f64(),
        }
    }
}

/// Output device latency terms, in frames. macOS reads them from CoreAudio
/// (P0 lesson: latency and safety offset live in the **output** scope, and
/// the default-output selector is `'dOut'`); elsewhere they are unknown and
/// only the buffer size counts.
#[cfg(target_os = "macos")]
fn device_latency() -> Option<Latency> {
    let device = coreaudio::u32_property(
        coreaudio::SYSTEM_OBJECT,
        coreaudio::DEFAULT_OUTPUT_DEVICE,
        coreaudio::SCOPE_GLOBAL,
    )?;
    Some(Latency {
        buffer_frames: coreaudio::u32_property(
            device,
            coreaudio::fourcc(b"fsiz"),
            coreaudio::SCOPE_GLOBAL,
        )?,
        device_frames: coreaudio::u32_property(
            device,
            coreaudio::fourcc(b"ltnc"),
            coreaudio::SCOPE_OUTPUT,
        )?,
        safety_frames: coreaudio::u32_property(
            device,
            coreaudio::fourcc(b"saft"),
            coreaudio::SCOPE_OUTPUT,
        )?,
    })
}

#[cfg(not(target_os = "macos"))]
fn device_latency() -> Option<Latency> {
    None
}

/// Builds the audio clock for a device running at `rate`, or `None`-style
/// system clocking when latency is unknowable (the buffer size alone is
/// then reported by the device itself).
pub(crate) fn make_audio_clock(rate: u32, buffer_frames: u32) -> Arc<Clock> {
    let latency_frames = f64::from(device_latency().map_or(buffer_frames, |latency| {
        latency.total_frames().max(buffer_frames)
    }));
    Clock::new(rate, latency_frames)
}

/// The transport around a `MediaClock`: the position the play segment
/// started at, and whether the transport is running.
///
/// - Audio mode: `heard` advances only while the output callback anchors
///   it (`running`), so `position = base + heard` freezes on pause by
///   itself; play/seek just re-anchor `base`.
/// - System mode: elapsed wall time since the segment started stands in
///   for `heard`; pausing absorbs the elapsed time into `base`.
pub(crate) struct TransportClock {
    media: MediaClock,
    /// Audio mode: the position the current play segment started at, and
    /// the `heard` reading at that moment. `position = anchor_pos +
    /// (heard_now − anchor_heard)` — both unsigned, so the anchor must be
    /// taken as a pair rather than subtracting into a base (the position
    /// can legitimately restart at zero while `heard` keeps growing).
    anchor_pos_us: AtomicU64,
    anchor_heard_us: AtomicU64,
    /// System mode: the paused position and when the current play segment
    /// started.
    base_us: AtomicU64,
    segment_started: std::sync::Mutex<Option<Instant>>,
    /// Upper bound for the reported position (microseconds): the engine
    /// clamps to the timeline duration when playback reaches the end, so
    /// the extrapolating clock cannot overshoot past the stop point.
    cap_us: AtomicU64,
}

impl TransportClock {
    pub(crate) fn new(media: MediaClock) -> TransportClock {
        TransportClock {
            media,
            anchor_pos_us: AtomicU64::new(0),
            anchor_heard_us: AtomicU64::new(0),
            base_us: AtomicU64::new(0),
            segment_started: std::sync::Mutex::new(None),
            cap_us: AtomicU64::new(u64::MAX),
        }
    }

    /// Clamps the reported position to `cap` (used for the end-of-timeline
    /// stop); [`TransportClock::clear_cap`] lifts it again.
    pub(crate) fn set_cap(&self, position: Duration) {
        self.cap_us.store(
            u64::try_from(position.as_micros()).unwrap_or(u64::MAX),
            Ordering::SeqCst,
        );
    }

    pub(crate) fn clear_cap(&self) {
        self.cap_us.store(u64::MAX, Ordering::SeqCst);
    }

    /// Anchors the transport so `position()` reads `position` from now on,
    /// in the current running state (audio mode subtracts the running
    /// clock; system mode restarts the segment when playing).
    fn anchor(&self, position: Duration, running: &AtomicBool) {
        let now = Instant::now();
        match &self.media {
            MediaClock::Audio(_) => {
                self.anchor_pos_us
                    .store(micros_of(position), Ordering::SeqCst);
                self.anchor_heard_us.store(
                    seconds_to_micros(self.media.heard_seconds(now)),
                    Ordering::SeqCst,
                );
            }
            MediaClock::System(_) => {
                self.base_us.store(micros_of(position), Ordering::SeqCst);
                if running.load(Ordering::SeqCst) {
                    *self
                        .segment_started
                        .lock()
                        .expect("transport clock lock poisoned") = Some(now);
                }
            }
        }
    }

    /// Starts (or resumes) playing from `position`. UI/worker-thread work.
    /// `running` flips first: the anchor installs the segment start only
    /// when the transport is running (system mode).
    pub(crate) fn start_segment(&self, position: Duration, running: &AtomicBool) {
        running.store(true, Ordering::SeqCst);
        self.anchor(position, running);
    }

    /// Stops; the position stays where it is.
    pub(crate) fn stop_segment(&self, running: &AtomicBool) {
        match &self.media {
            MediaClock::Audio(_) => {
                // `heard` freezes on its own once the callback stops
                // anchoring; `base` must not absorb it or play would
                // double-count on resume.
            }
            MediaClock::System(_) => {
                let now = Instant::now();
                let started = self
                    .segment_started
                    .lock()
                    .expect("transport clock lock poisoned")
                    .take();
                if let Some(started) = started {
                    let elapsed = micros_of(now.saturating_duration_since(started));
                    self.base_us.fetch_add(elapsed, Ordering::SeqCst);
                }
            }
        }
        running.store(false, Ordering::SeqCst);
    }

    /// Jumps the transport to `position`; valid while paused or playing —
    /// while playing this re-anchors without touching the running clock.
    pub(crate) fn jump_to(&self, position: Duration, running: &AtomicBool) {
        self.anchor(position, running);
    }

    /// The current transport position.
    pub(crate) fn position(&self, running: &AtomicBool) -> Duration {
        let now = Instant::now();
        let position_us = match &self.media {
            // `heard` advances only while the callback anchors it, so this
            // freezes by itself when the transport pauses. The anchor pair
            // avoids the negative-base problem of `position − heard`.
            MediaClock::Audio(_) => {
                let heard_now = seconds_to_micros(self.media.heard_seconds(now));
                let anchor_heard = self.anchor_heard_us.load(Ordering::SeqCst);
                let elapsed = heard_now.saturating_sub(anchor_heard);
                self.anchor_pos_us
                    .load(Ordering::SeqCst)
                    .saturating_add(elapsed)
            }
            MediaClock::System(_) => {
                let base = self.base_us.load(Ordering::SeqCst);
                if running.load(Ordering::SeqCst) {
                    let started = self
                        .segment_started
                        .lock()
                        .expect("transport clock lock poisoned")
                        .unwrap_or(now);
                    base.saturating_add(micros_of(now.saturating_duration_since(started)))
                } else {
                    base
                }
            }
        };
        micros_to_duration(position_us.min(self.cap_us.load(Ordering::SeqCst)))
    }
}

fn micros_of(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn seconds_to_micros(secs: f64) -> u64 {
    if secs <= 0.0 {
        0
    } else {
        let micros = secs * 1_000_000.0;
        if micros >= u64::MAX as f64 {
            u64::MAX
        } else {
            micros as u64
        }
    }
}

fn micros_to_duration(micros: u64) -> Duration {
    Duration::from_micros(micros)
}

#[cfg(target_os = "macos")]
mod coreaudio {
    use std::ffi::c_void;

    #[repr(C)]
    struct PropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const PropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            data_size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    pub(crate) const SYSTEM_OBJECT: u32 = 1;
    pub(crate) const DEFAULT_OUTPUT_DEVICE: u32 = fourcc(b"dOut");
    pub(crate) const SCOPE_GLOBAL: u32 = fourcc(b"glob");
    pub(crate) const SCOPE_OUTPUT: u32 = fourcc(b"outp");
    const ELEMENT_MAIN: u32 = 0;

    pub(crate) const fn fourcc(code: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*code)
    }

    /// Reads a UInt32 property of an audio object in the given scope.
    pub(crate) fn u32_property(object: u32, selector: u32, scope: u32) -> Option<u32> {
        let address = PropertyAddress {
            selector,
            scope,
            element: ELEMENT_MAIN,
        };
        let mut value: u32 = 0;
        let mut size = u32::try_from(std::mem::size_of::<u32>()).ok()?;
        // SAFETY: `address` is valid for the call; `value` is writable for
        // `size` bytes, which is what a UInt32 property needs. CoreAudio is
        // already linked through cpal.
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                (&mut value as *mut u32).cast(),
            )
        };
        (status == 0).then_some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Audio mode: position advances only while running, freezes on pause,
    /// and a jump re-anchors without losing the running clock.
    #[test]
    fn transport_clock_audio_mode_freezes_and_jumps() {
        let media = MediaClock::System(Instant::now());
        let transport = TransportClock::new(media);
        let running = AtomicBool::new(false);

        // System mode paused: position stays at the base.
        transport.base_us.store(2_000_000, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(15));
        assert_eq!(transport.position(&running), Duration::from_secs(2));

        // Playing: advances from the base.
        transport.start_segment(Duration::from_secs(2), &running);
        std::thread::sleep(Duration::from_millis(60));
        let position = transport.position(&running);
        assert!(
            position >= Duration::from_millis(2050),
            "position {position:?} should be past 2.05 s"
        );

        // Pause freezes (system mode absorbs the elapsed time).
        transport.stop_segment(&running);
        let frozen = transport.position(&running);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(transport.position(&running), frozen);

        // Jump while paused moves the base exactly.
        transport.jump_to(Duration::from_millis(500), &running);
        assert_eq!(transport.position(&running), Duration::from_millis(500));
    }
}

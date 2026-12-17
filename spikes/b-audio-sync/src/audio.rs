//! cpal output and the audio clock the picture follows.
//!
//! Sound is the master clock. The output callback counts the frames it hands
//! to the device and stamps the moment it ran; from that the picture can ask
//! "what will be heard at instant X" at any time, on any thread:
//!
//! ```text
//! submitted(X) = frames_after_last_callback + (X - last_callback) * rate
//! heard(X)    = submitted(X) - buffer_frames - device_latency - safety_offset
//! ```
//!
//! The three latency terms are what CoreAudio charges to an output device
//! (cpal adds up the same ones internally). Between callbacks the position is
//! extrapolated at the nominal rate, so a device clock that runs a little
//! fast or slow cannot make picture and sound drift apart: every callback
//! re-anchors the timeline to what the device actually consumed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Context as _;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig};

use crate::args::Args;
use crate::pcm::Pcm;

/// What the device adds between "handed to cpal" and "audible", in frames.
#[derive(Clone, Copy, Debug)]
pub struct Latency {
    /// Frames per I/O cycle.
    pub buffer_frames: u32,
    pub device_frames: u32,
    pub safety_frames: u32,
}

impl Latency {
    pub fn total_frames(&self) -> u32 {
        self.buffer_frames + self.device_frames + self.safety_frames
    }
}

/// Facts about the output device and stream, for the report.
#[derive(Clone)]
pub struct DeviceInfo {
    pub name: String,
    pub rate: u32,
    pub channels: u16,
    pub sample_format: SampleFormat,
    /// Buffer size asked from cpal; `None` leaves it to the device.
    pub requested_buffer_frames: Option<u32>,
    pub latency: Option<Latency>,
}

/// Best-effort statistics; the audio callback never waits for them.
struct ClockState {
    callbacks: u64,
    /// Frames in the last callback: the I/O cycle as the stream really got it.
    callback_frames: u32,
    /// Per callback: (interval since the previous one) - (frames in between) / rate, in ms.
    /// Capped so a long run cannot grow it without bound.
    callback_jitter: Vec<f64>,
    last_callback: Option<(Instant, u64)>,
}

/// The audio clock, shared between the real-time callback and the UI.
///
/// The callback's essential bookkeeping is two atomic stores and needs no
/// lock: blocking the audio thread, or allocating on it, is how streams start
/// to stutter. Statistics are taken under `try_lock` (never a blocking lock)
/// into a list that is allocated up front, and are simply skipped while the
/// UI is reading them. So the callback neither blocks nor allocates.
pub struct Clock {
    /// Frames handed to the device so far.
    submitted: AtomicU64,
    /// Nanoseconds since `origin` when the last callback started. Written
    /// after `submitted`, so a reader that sees it unchanged before and after
    /// reading `submitted` has a consistent pair.
    last_callback_nanos: AtomicU64,
    /// Frames between "submitted" and "audible", times 1000.
    latency_milliframes: AtomicU64,
    stats: Mutex<ClockState>,
    origin: Instant,
    pub rate: u32,
}

/// Capacity of the jitter sample list (about 18 minutes at 256 frames). It is
/// allocated once, before the stream starts, and never grown: past the
/// capacity new samples are dropped, so the audio thread never allocates.
const MAX_JITTER_SAMPLES: usize = 200_000;

impl Clock {
    fn new(rate: u32, latency_frames: f64) -> Self {
        Self {
            submitted: AtomicU64::new(0),
            last_callback_nanos: AtomicU64::new(0),
            latency_milliframes: AtomicU64::new((latency_frames * 1000.0) as u64),
            stats: Mutex::new(ClockState {
                callbacks: 0,
                callback_frames: 0,
                callback_jitter: Vec::with_capacity(MAX_JITTER_SAMPLES),
                last_callback: None,
            }),
            origin: Instant::now(),
            rate,
        }
    }

    fn nanos(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.origin).as_nanos()).unwrap_or(u64::MAX)
    }

    /// Called by the output callback before it writes `frames`.
    /// Returns the timeline frame index the buffer starts at.
    fn on_callback(&self, frames: u64) -> u64 {
        let now = Instant::now();
        let before = self.submitted.fetch_add(frames, Ordering::SeqCst);
        self.last_callback_nanos
            .store(self.nanos(now), Ordering::SeqCst);
        if let Ok(mut stats) = self.stats.try_lock() {
            if let Some((previous_at, previous_frames)) = stats.last_callback {
                let expected = (before - previous_frames) as f64 / f64::from(self.rate);
                if stats.callback_jitter.len() < MAX_JITTER_SAMPLES {
                    stats
                        .callback_jitter
                        .push((now - previous_at).as_secs_f64() * 1000.0 - expected * 1000.0);
                }
            }
            stats.last_callback = Some((now, before));
            stats.callback_frames = u32::try_from(frames).unwrap_or(u32::MAX);
            stats.callbacks += 1;
        }
        before
    }

    /// Timeline position, in seconds, that the device is playing at `at`.
    pub fn heard_seconds(&self, at: Instant) -> f64 {
        let at_nanos = self.nanos(at);
        let (callback_nanos, submitted) = self.read_anchor();
        if callback_nanos == 0 {
            return 0.0;
        }
        // Nanoseconds since the last callback as f64: no narrower integer on
        // the way, or the position would silently stop at that integer's range.
        let since_secs = at_nanos.saturating_sub(callback_nanos) as f64 / 1e9;
        let rate = f64::from(self.rate);
        let submitted = submitted as f64 + since_secs * rate;
        let latency = self.latency_milliframes.load(Ordering::Relaxed) as f64 / 1000.0;
        (submitted - latency) / rate
    }

    /// `(time of the last callback, frames submitted by then)`, or `(0, 0)`
    /// before the first callback.
    fn read_anchor(&self) -> (u64, u64) {
        for _ in 0..4 {
            let before = self.last_callback_nanos.load(Ordering::SeqCst);
            let submitted = self.submitted.load(Ordering::SeqCst);
            if before == self.last_callback_nanos.load(Ordering::SeqCst) {
                return (before, submitted);
            }
        }
        (
            self.last_callback_nanos.load(Ordering::SeqCst),
            self.submitted.load(Ordering::SeqCst),
        )
    }

    fn set_latency_frames(&self, frames: f64) {
        self.latency_milliframes
            .store((frames * 1000.0) as u64, Ordering::Relaxed);
    }

    pub fn callbacks(&self) -> u64 {
        self.stats.lock().expect("audio stats poisoned").callbacks
    }

    /// Callback timing jitter in milliseconds.
    pub fn callback_jitter(&self) -> Vec<f64> {
        self.stats
            .lock()
            .expect("audio stats poisoned")
            .callback_jitter
            .clone()
    }

    /// Frames the stream hands over per callback (0 before the first one).
    pub fn callback_frames(&self) -> u32 {
        self.stats
            .lock()
            .expect("audio stats poisoned")
            .callback_frames
    }
}

/// Sample rate of the default output device, to decode at before playing.
pub fn default_output_rate() -> anyhow::Result<u32> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("no default output device")?;
    Ok(device
        .default_output_config()
        .context("default output config")?
        .sample_rate())
}

/// A running output stream. Dropping it stops playback.
pub struct Playback {
    pub clock: Arc<Clock>,
    pub info: DeviceInfo,
    _stream: cpal::Stream,
}

/// Opens the default output device and starts playing `pcm` in a loop.
///
/// `pcm` must already be f32 interleaved at the device's sample rate.
pub fn start(pcm: Arc<Pcm>, args: &Args) -> anyhow::Result<Playback> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("no default output device")?;
    let supported = device
        .default_output_config()
        .context("default output config")?;
    let sample_format = supported.sample_format();
    let mut config: StreamConfig = supported.into();
    let requested_buffer_frames = (args.buffer_frames > 0).then_some(args.buffer_frames);
    if let Some(frames) = requested_buffer_frames {
        config.buffer_size = BufferSize::Fixed(frames);
    }
    let rate = config.sample_rate;
    let channels = config.channels;
    let device_latency = device_latency();
    let negotiated = device_latency.map_or(512, |latency| latency.buffer_frames);
    let latency_frames =
        f64::from(device_latency.map_or(negotiated, |latency| latency.total_frames()));
    let clock = Arc::new(Clock::new(rate, latency_frames));

    let fill = {
        let clock = clock.clone();
        move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
            let frame_len = usize::from(channels);
            let before = clock.on_callback((data.len() / frame_len) as u64);
            for (index, out) in data.iter_mut().enumerate() {
                *out = pcm.at(before + (index / frame_len) as u64, index % frame_len);
            }
        }
    };
    let on_error = |error| eprintln!("spike-b-audio: audio stream error: {error}");
    anyhow::ensure!(
        sample_format == SampleFormat::F32,
        "unsupported output sample format {sample_format:?}; expected f32"
    );
    let stream = match device.build_output_stream(config, fill.clone(), on_error, None) {
        Ok(stream) => stream,
        // The device may refuse the requested buffer size; take its default.
        Err(_) if requested_buffer_frames.is_some() => {
            let mut fallback: StreamConfig = supported.into();
            fallback.buffer_size = BufferSize::Default;
            device
                .build_output_stream(fallback, fill, on_error, None)
                .context("building the output stream")?
        }
        Err(error) => return Err(error).context("building the output stream"),
    };
    stream.play().context("starting the output stream")?;

    // The size the stream really got beats both the request and the guess.
    let actual_buffer = stream.buffer_size().ok();
    let latency = device_latency.map(|latency| match actual_buffer {
        Some(actual) => Latency {
            buffer_frames: actual,
            ..latency
        },
        None => latency,
    });
    clock.set_latency_frames(f64::from(
        latency.map_or(actual_buffer.unwrap_or(negotiated), |latency| {
            latency.total_frames()
        }),
    ));
    Ok(Playback {
        clock,
        info: DeviceInfo {
            name: device.to_string(),
            rate,
            channels,
            sample_format,
            requested_buffer_frames,
            latency,
        },
        _stream: stream,
    })
}

/// Output device latency terms, in frames. macOS reads them from CoreAudio;
/// elsewhere they are unknown and the buffer size alone is assumed.
#[cfg(target_os = "macos")]
fn device_latency() -> Option<Latency> {
    use coreaudio::{
        DEFAULT_OUTPUT_DEVICE, SCOPE_GLOBAL, SCOPE_OUTPUT, SYSTEM_OBJECT, fourcc, u32_property,
    };
    let device = u32_property(SYSTEM_OBJECT, DEFAULT_OUTPUT_DEVICE, SCOPE_GLOBAL)?;
    Some(Latency {
        // The I/O buffer size is global; latency and safety offset live in the output scope.
        buffer_frames: u32_property(device, fourcc(b"fsiz"), SCOPE_GLOBAL)?,
        device_frames: u32_property(device, fourcc(b"ltnc"), SCOPE_OUTPUT)?,
        safety_frames: u32_property(device, fourcc(b"saft"), SCOPE_OUTPUT)?,
    })
}

#[cfg(not(target_os = "macos"))]
fn device_latency() -> Option<Latency> {
    None
}

/// The few CoreAudio property calls the clock needs. CoreAudio.framework is
/// already linked through cpal.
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

    pub const SYSTEM_OBJECT: u32 = 1;
    pub const DEFAULT_OUTPUT_DEVICE: u32 = fourcc(b"dOut");
    pub const SCOPE_GLOBAL: u32 = fourcc(b"glob");
    pub const SCOPE_OUTPUT: u32 = fourcc(b"outp");
    const ELEMENT_MAIN: u32 = 0;

    pub const fn fourcc(code: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*code)
    }

    /// Reads a UInt32 property of an audio object in the given scope.
    pub fn u32_property(object: u32, selector: u32, scope: u32) -> Option<u32> {
        let address = PropertyAddress {
            selector,
            scope,
            element: ELEMENT_MAIN,
        };
        let mut value: u32 = 0;
        let mut size = u32::try_from(std::mem::size_of::<u32>()).ok()?;
        // SAFETY: `address` is valid for the call; `value` is writable for
        // `size` bytes, which is what a UInt32 property needs.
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
    use std::time::Duration;

    use super::*;

    /// `Instant` arithmetic is not exact to the nanosecond, and need not be:
    /// a microsecond still tells the right answer apart from the 0.7 s the
    /// old u32 clamp used to lose.
    const MICROSECOND: f64 = 1e-6;

    /// A clock whose origin is already in the past. A callback landing on
    /// the same clock tick as `Clock::new` would leave its anchor at 0,
    /// which `heard_seconds` takes for "no callback yet"; the stream takes
    /// milliseconds to start, so that cannot happen in a run, but it does
    /// in a test that calls back right away.
    fn clock_past_origin(rate: u32, latency_frames: f64) -> Clock {
        let clock = Clock::new(rate, latency_frames);
        while Instant::now() == clock.origin {
            std::hint::spin_loop();
        }
        clock
    }

    /// `origin + the anchor of the last callback + lead`
    fn moment(clock: &Clock, lead: Duration) -> Instant {
        let anchor = clock.last_callback_nanos.load(Ordering::SeqCst);
        clock.origin + Duration::from_nanos(anchor) + lead
    }

    #[test]
    fn heard_time_is_anchored_to_the_callback() {
        let clock = clock_past_origin(48_000, 364.0);
        assert_eq!(clock.heard_seconds(Instant::now()), 0.0);
        clock.on_callback(256);
        let now = moment(&clock, Duration::ZERO);
        // 256 frames submitted, 364 frames still ahead of the listener.
        let at_callback = (256.0 - 364.0) / 48_000.0;
        assert!((clock.heard_seconds(now) - at_callback).abs() < MICROSECOND);
        // Between callbacks the position advances with the sample rate.
        let later = moment(&clock, Duration::from_millis(10));
        assert!(
            (clock.heard_seconds(later) - clock.heard_seconds(now) - 0.010).abs() < MICROSECOND
        );
    }

    /// Regression (review B): the time since the last callback used to pass
    /// through a u32, so the position silently stopped 4.29 s after it.
    #[test]
    fn heard_time_extrapolates_past_u32_nanoseconds() {
        let clock = clock_past_origin(48_000, 0.0);
        clock.on_callback(256);
        let later = moment(&clock, Duration::from_secs(5));
        let heard = clock.heard_seconds(later);
        let expected = 5.0 + 256.0 / 48_000.0;
        assert!(
            (heard - expected).abs() < MICROSECOND,
            "heard {heard:.9}, expected {expected:.9}"
        );
    }

    /// Regression (review C): the callback must not allocate. Past its fixed
    /// capacity the jitter list is left alone.
    #[test]
    fn jitter_list_never_grows() {
        let clock = Clock::new(48_000, 0.0);
        let capacity = clock.stats.lock().unwrap().callback_jitter.capacity();
        for _ in 0..(MAX_JITTER_SAMPLES as u64 + 10) {
            clock.on_callback(256);
        }
        let stats = clock.stats.lock().unwrap();
        assert_eq!(stats.callbacks as usize, MAX_JITTER_SAMPLES + 10);
        // The first callback has no predecessor to compare with.
        assert_eq!(stats.callback_jitter.len(), MAX_JITTER_SAMPLES);
        assert_eq!(stats.callback_jitter.capacity(), capacity);
    }
}

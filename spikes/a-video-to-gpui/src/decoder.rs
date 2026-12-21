//! FFmpeg side of the spike: demux, software decode, YUV -> BGRA, hand the
//! pixels to the UI thread as a `gpui::RenderImage`.
//!
//! Every copy on this path is timed separately so the results can say where
//! the milliseconds go:
//!
//! 1. `decode`  demux + `send_packet` / `receive_frame` (libavcodec, frame threads)
//! 2. `sws`     `sws_scale` YUV420P -> BGRA into an FFmpeg-allocated frame
//! 3. `pack`    row-wise copy into the tight `Vec<u8>` GPUI takes ownership of
//! 4. `blocked` time spent waiting because the UI queue is full (back-pressure)
//!
//! Step 3 exists because FFmpeg pads row strides and GPUI wants one contiguous
//! buffer. It is a plain memcpy and is reported apart from the scaler.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use ffmpeg_next as ffmpeg;
use ffmpeg_next::codec::threading;
use ffmpeg_next::color::{Range, Space};
use ffmpeg_next::ffi;
use ffmpeg_next::format::Pixel;
use ffmpeg_next::frame::Video;
use ffmpeg_next::software::scaling::{self, flag::Flags as ScalingFlags};
use gpui::RenderImage;
use image::RgbaImage;
use smallvec::SmallVec;

use crate::args::{Args, HwAccel, Mode};
use crate::stats::Samples;
use crate::sysinfo::{process_cpu_time, thread_cpu_time, videotoolbox_service_cpu};

// ---- VideoToolbox hardware backend ----------------------------------------
//
// The same pattern editroom-media verified (`crates/editroom-media/src/hw.rs`):
// an `AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX` device context, a
// `get_format` callback that picks `AV_PIX_FMT_VIDEOTOOLBOX`, decoder threads
// pinned to 1 (frame threading is incompatible with hwaccel), and
// `av_hwframe_transfer_data` to read each frame back into system memory (NV12)
// before `sws_scale`. The spike keeps its own copy of these ~70 lines because
// `editroom-media::hw` is crate-private and the spike must measure the raw
// FFmpeg pipeline, not the product wrapper.

/// Owns one VideoToolbox device reference for a decoder context.
struct HwDevice {
    device: *mut ffi::AVBufferRef,
}

// SAFETY: the reference is refcounted by libavutil and only touched from the
// decoder thread that owns it (created there, dropped there).
unsafe impl Send for HwDevice {}

impl HwDevice {
    fn videotoolbox() -> Result<Self, String> {
        let mut device: *mut ffi::AVBufferRef = std::ptr::null_mut();
        // SAFETY: `device` is a stack slot the call fills on success; the
        // remaining arguments are the documented null/zero defaults.
        let status = unsafe {
            ffi::av_hwdevice_ctx_create(
                &mut device,
                ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            )
        };
        if status >= 0 && !device.is_null() {
            return Ok(Self { device });
        }
        if !device.is_null() {
            // SAFETY: a reference the failed call still allocated.
            unsafe { ffi::av_buffer_unref(&mut device) };
        }
        Err(format!(
            "av_hwdevice_ctx_create(VideoToolbox) failed ({status})"
        ))
    }
}

impl Drop for HwDevice {
    fn drop(&mut self) {
        if !self.device.is_null() {
            // SAFETY: live reference created by av_hwdevice_ctx_create and
            // not freed anywhere else.
            unsafe { ffi::av_buffer_unref(&mut self.device) };
        }
    }
}

/// `get_format`: prefer the VideoToolbox format when the decoder offers it,
/// otherwise the first software format (so a decoder without the hw format
/// still runs, and the frame format tells the caller which path was used).
///
/// SAFETY (whole function): FFmpeg calls this during `avcodec_open2` and on
/// reconfiguration with an `AV_PIX_FMT_NONE`-terminated list of pixel formats.
unsafe extern "C" fn prefer_videotoolbox_format(
    _context: *mut ffi::AVCodecContext,
    formats: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    if formats.is_null() {
        return ffi::AVPixelFormat::AV_PIX_FMT_NONE;
    }
    let mut index = 0usize;
    let mut first_software = ffi::AVPixelFormat::AV_PIX_FMT_NONE;
    loop {
        // SAFETY: the list is terminated by AV_PIX_FMT_NONE (checked below).
        let format = unsafe { *formats.add(index) };
        if format == ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            return first_software;
        }
        if format == ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX {
            return format;
        }
        if first_software == ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            first_software = format;
        }
        index += 1;
    }
}

/// Installs the VideoToolbox callback and device on an unopened context and
/// pins the decoder to one thread.
fn attach_videotoolbox(
    context: &mut ffmpeg::codec::Context,
    device: &HwDevice,
) -> Result<(), String> {
    // SAFETY: the context is a valid, not yet opened AVCodecContext; the
    // written fields are the documented hwaccel knobs and the context takes
    // its own reference from av_buffer_ref (freed in avcodec_free_context).
    unsafe {
        let raw = context.as_mut_ptr();
        (*raw).get_format = Some(prefer_videotoolbox_format);
        (*raw).thread_count = 1;
        let reference = ffi::av_buffer_ref(device.device);
        if reference.is_null() {
            return Err("av_buffer_ref(hw_device_ctx) failed".to_owned());
        }
        (*raw).hw_device_ctx = reference;
    }
    Ok(())
}

/// Whether opening the decoder settled on a hardware pixel format (the
/// decoder records the software format it converts to on readback).
fn videotoolbox_engaged(context: &ffmpeg::codec::Context) -> bool {
    // SAFETY: scalar read of a field FFmpeg maintains on an open context.
    unsafe { (*context.as_ptr()).sw_pix_fmt != ffi::AVPixelFormat::AV_PIX_FMT_NONE }
}

/// Whether a decoded frame still lives on the VideoToolbox surface.
pub(crate) fn is_videotoolbox_frame(frame: &Video) -> bool {
    frame.format() == Pixel::from(ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX)
}

/// Copies a hardware frame back into system memory (usually NV12). The
/// returned frame owns its buffers and frees them on drop.
fn readback_hw_frame(frame: &Video) -> anyhow::Result<Video> {
    // SAFETY: `sw` is freshly allocated; av_hwframe_transfer_data fills its
    // buffers, which Video::drop (av_frame_free) releases. On failure the
    // empty frame is freed explicitly.
    unsafe {
        let mut sw = ffi::av_frame_alloc();
        if sw.is_null() {
            anyhow::bail!("av_frame_alloc (hardware readback) failed");
        }
        let status = ffi::av_hwframe_transfer_data(sw, frame.as_ptr(), 0);
        if status < 0 {
            ffi::av_frame_free(&mut sw);
            anyhow::bail!("av_hwframe_transfer_data failed ({status})");
        }
        // The transfer moves pixels but not timing metadata (same as
        // editroom-media/src/hw.rs): carry pts / best_effort_timestamp /
        // duration over so anything reading the software frame keeps them.
        // SAFETY: both frames are live AVFrames; scalar field copies only.
        let hw = *frame.as_ptr();
        (*sw).pts = hw.pts;
        (*sw).best_effort_timestamp = hw.best_effort_timestamp;
        (*sw).duration = hw.duration;
        Ok(Video::wrap(sw))
    }
}

/// Stream-level colour description; hardware readback frames lose the
/// per-frame tags, so the stream's values are the fallback.
#[derive(Clone, Copy)]
struct ColorInfo {
    space: Space,
    range: Range,
}

impl ColorInfo {
    fn resolve(self, frame: &Video) -> Self {
        let space = match frame.color_space() {
            Space::Unspecified => self.space,
            tagged => tagged,
        };
        let range = match frame.color_range() {
            Range::Unspecified => self.range,
            tagged => tagged,
        };
        Self { space, range }
    }
}

/// Demuxer stream facts plus an opened decoder, shared by the decode, seek
/// and multi-stream modes.
pub(crate) struct OpenVideo {
    pub(crate) stream_index: usize,
    pub(crate) seconds_per_tick: f64,
    pub(crate) decoder: ffmpeg::codec::decoder::video::Video,
    /// Keeps the device reference alive while the decoder uses it.
    _device: Option<HwDevice>,
    /// Why hardware was not attached (device creation / attach failure).
    pub(crate) hw_error: Option<String>,
    pub(crate) hw_engaged_at_open: bool,
    color: ColorInfo,
}

pub(crate) fn open_video(
    ictx: &mut ffmpeg::format::context::Input,
    threads: usize,
    hw: HwAccel,
) -> anyhow::Result<OpenVideo> {
    let (stream_index, time_base, parameters) = {
        let stream = ictx
            .streams()
            .best(ffmpeg::media::Type::Video)
            .context("no video stream")?;
        (stream.index(), stream.time_base(), stream.parameters())
    };
    let seconds_per_tick = f64::from(time_base.0) / f64::from(time_base.1);
    let mut context =
        ffmpeg::codec::Context::from_parameters(parameters).context("codec parameters")?;
    let mut device: Option<HwDevice> = None;
    let mut hw_error: Option<String> = None;
    if hw == HwAccel::VideoToolbox {
        match HwDevice::videotoolbox() {
            Ok(created) => match attach_videotoolbox(&mut context, &created) {
                Ok(()) => device = Some(created),
                Err(why) => hw_error = Some(why),
            },
            Err(why) => hw_error = Some(why),
        }
    }
    if device.is_none() {
        // Software path: libavcodec frame threads (0 = automatic).
        #[allow(clippy::needless_update)]
        let config = threading::Config {
            kind: threading::Type::Frame,
            count: threads,
            ..Default::default()
        };
        context.set_threading(config);
    }
    let decoder = context.decoder().video().context("open decoder")?;
    let hw_engaged_at_open = device
        .as_ref()
        .is_some_and(|_| videotoolbox_engaged(&decoder));
    let color = ColorInfo {
        space: decoder.color_space(),
        range: decoder.color_range(),
    };
    Ok(OpenVideo {
        stream_index,
        seconds_per_tick,
        decoder,
        _device: device,
        hw_error,
        hw_engaged_at_open,
        color,
    })
}

/// Static facts about the clip's video stream.
#[derive(Clone, Debug)]
pub struct Probe {
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub profile: String,
    pub pix_fmt: String,
    pub fps: f64,
    pub duration_s: f64,
    pub frames: u64,
    pub bit_rate_kbps: u64,
}

impl Probe {
    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let input =
            ffmpeg::format::input(path).with_context(|| format!("opening {}", path.display()))?;
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .context("no video stream")?;
        let rate = stream.avg_frame_rate();
        let fps = if rate.1 != 0 {
            rate.0 as f64 / rate.1 as f64
        } else {
            0.0
        };
        // Width, height, pixel format and profile live on the codec context that
        // `avcodec_parameters_to_context` fills; opening the decoder is not needed.
        let params = stream.parameters();
        let context = ffmpeg::codec::Context::from_parameters(params.clone())?;
        let video = context.decoder().video()?;
        Ok(Self {
            width: video.width(),
            height: video.height(),
            codec: codec_name(params.id()),
            profile: profile_name(video.profile()),
            pix_fmt: format!("{:?}", video.format()),
            fps,
            duration_s: input.duration() as f64 / ffmpeg::ffi::AV_TIME_BASE as f64,
            frames: stream.frames().max(0) as u64,
            bit_rate_kbps: (params.bit_rate().max(0) / 1000) as u64,
        })
    }
}

/// `H264(High)` (the `Debug` form) becomes `H264 High`.
fn profile_name(profile: ffmpeg::codec::Profile) -> String {
    let debug = format!("{profile:?}");
    match debug.split_once('(') {
        Some((codec, level)) => format!("{codec} {}", level.trim_end_matches(')')),
        None => debug,
    }
}

/// The decoder's own name, e.g. `h264`, falling back to the codec id.
fn codec_name(id: ffmpeg::codec::Id) -> String {
    ffmpeg::codec::decoder::find(id)
        .map(|codec| codec.name().to_owned())
        .unwrap_or_else(|| format!("{id:?}").to_lowercase())
}

/// One decoded frame on its way to the UI thread.
pub struct DecodedFrame {
    pub image: Arc<RenderImage>,
    /// Presentation timestamp in seconds on the clip timeline.
    pub pts: f64,
    /// When `pack` finished (process-wide monotonic clock).
    pub done: Instant,
    pub sws_ms: f64,
    pub pack_ms: f64,
    /// Hardware frames: `av_hwframe_transfer_data` time (0 for software).
    pub readback_ms: f64,
}

/// Where finished frames go.
pub enum Sink {
    /// Bounded queue to the UI thread.
    Queue(SyncSender<DecodedFrame>),
    /// Nowhere: `--mode decode` measures the media side alone.
    Discard,
}

impl Sink {
    /// Hands `frame` to the UI thread, blocking while the queue is full.
    ///
    /// Returns the time spent blocked and whether the frame was accepted.
    fn deliver(&mut self, frame: DecodedFrame, stop: &AtomicBool) -> (Duration, bool) {
        let Self::Queue(tx) = self else {
            return (Duration::ZERO, true);
        };
        let started = Instant::now();
        let mut pending = frame;
        loop {
            match tx.try_send(pending) {
                Ok(()) => return (started.elapsed(), true),
                Err(TrySendError::Full(frame)) => {
                    if stop.load(Ordering::Relaxed) {
                        return (started.elapsed(), false);
                    }
                    pending = frame;
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(TrySendError::Disconnected(_)) => return (started.elapsed(), false),
            }
        }
    }
}

/// Everything the decoder thread accumulated, returned when it stops.
#[derive(Debug, Default)]
pub struct DecodeTotals {
    pub frames: u64,
    pub packets: u64,
    pub passes: u64,
    pub errors: u64,
    /// Seconds spent inside libavcodec (demux excluded).
    pub decode_s: f64,
    pub sws: Samples,
    pub pack: Samples,
    /// Seconds spent blocked on a full UI queue.
    pub blocked_s: f64,
    /// CPU time of the decoder thread and the wall time of the measured window.
    pub cpu: Duration,
    pub wall: Duration,
    /// CPU time of the whole process over the measured window.
    pub process_cpu: Duration,
    pub threads: usize,
    /// Frames decoded since the thread started, warm-up included; tells an
    /// error after the window began from "nothing ever decoded".
    decoded_ever: u64,
    /// Start of the measured window with the CPU counters at that moment.
    window: Option<WindowStart>,
    // ---- decoder backend accounting (measured window) ----
    /// VideoToolbox was requested (`--hwaccel videotoolbox`).
    pub hw_requested: bool,
    /// Why hardware could not be attached (device/context failure), if any.
    pub hw_error: Option<String>,
    /// `sw_pix_fmt != NONE` right after opening: FFmpeg already picked a
    /// hardware format. The frame formats settle it definitively.
    pub hw_engaged_at_open: bool,
    /// Frames that came back as `AV_PIX_FMT_VIDEOTOOLBOX` and went through
    /// `av_hwframe_transfer_data`.
    pub hw_frames: u64,
    /// Frames that stayed in system memory (software decode / readback).
    pub sw_frames: u64,
    /// `av_hwframe_transfer_data` time per hardware frame (empty for software).
    pub readback: Samples,
    /// CPU of the system's `VTDecoderXPCService` processes over the measured
    /// window (macOS): where VideoToolbox actually decodes.
    pub xpc_cpu: Option<Duration>,
}

#[derive(Debug, Clone, Copy)]
struct WindowStart {
    wall: Instant,
    thread_cpu: Duration,
    process_cpu: Duration,
    xpc_service_cpu: Option<Duration>,
}

impl DecodeTotals {
    /// Starts the measured window the first time `now` has passed
    /// `count_from`. Whatever was accumulated before is warm-up and is
    /// dropped, so `--warmup` means the same thing in every mode.
    fn begin_window_if_due(&mut self, count_from: Instant, now: Instant) {
        if self.window.is_some() || now < count_from {
            return;
        }
        self.window = Some(WindowStart {
            wall: now,
            thread_cpu: thread_cpu_time(),
            process_cpu: process_cpu_time(),
            xpc_service_cpu: self.hw_requested.then(videotoolbox_service_cpu).flatten(),
        });
        self.frames = 0;
        self.packets = 0;
        self.decode_s = 0.0;
        self.sws = Samples::default();
        self.pack = Samples::default();
        self.readback = Samples::default();
        self.blocked_s = 0.0;
        self.hw_frames = 0;
        self.sw_frames = 0;
    }

    /// Frames per second the media side alone can sustain, i.e. with the
    /// time it sat blocked on the UI removed.
    pub fn unblocked_fps(&self) -> f64 {
        let busy = self.wall.as_secs_f64() - self.blocked_s;
        if busy > 0.0 {
            self.frames as f64 / busy
        } else {
            0.0
        }
    }
}

/// The decoder thread and its stop flag.
pub struct Decoder {
    pub stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<DecodeTotals>>,
}

impl Decoder {
    pub fn spawn(args: &Args, sink: Sink) -> anyhow::Result<Self> {
        let input: PathBuf = args
            .input
            .clone()
            .context("--input is required to decode")?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let threads = args.threads;
        let hw = args.hwaccel;
        // Only the headless mode is measured over the decoder's own totals;
        // the windowed modes measure from their first painted frame.
        let warmup = match args.mode {
            Mode::Decode => Duration::from_secs_f64(args.warmup),
            _ => Duration::ZERO,
        };
        let handle = std::thread::Builder::new()
            .name("spike-a-decode".into())
            .spawn(move || decode_loop(input, threads, hw, sink, &thread_stop, warmup))
            .context("spawning the decoder thread")?;
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }

    /// Signals the thread to stop and returns its totals.
    pub fn finish(mut self) -> DecodeTotals {
        self.stop.store(true, Ordering::Relaxed);
        match self.handle.take() {
            Some(handle) => join(handle),
            None => DecodeTotals::default(),
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            join(handle);
        }
    }
}

fn join(handle: JoinHandle<DecodeTotals>) -> DecodeTotals {
    handle.join().unwrap_or_else(|_| {
        eprintln!("spike-a-video: decoder thread panicked");
        DecodeTotals {
            errors: 1,
            ..Default::default()
        }
    })
}

/// Live pipeline decoder threads (`Decoder::spawn` → `decode_loop`).
/// `seek` and `multi` open their own decoders and must leave this at 0.
static LIVE_DECODER_THREADS: AtomicUsize = AtomicUsize::new(0);

/// Pipeline decoder threads alive right now (0 in `seek` / `multi`).
pub fn live_decoder_threads() -> usize {
    LIVE_DECODER_THREADS.load(Ordering::Relaxed)
}

struct LiveDecoderGuard;

impl LiveDecoderGuard {
    fn enter() -> Self {
        LIVE_DECODER_THREADS.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for LiveDecoderGuard {
    fn drop(&mut self) {
        LIVE_DECODER_THREADS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn decode_loop(
    input: PathBuf,
    threads: usize,
    hw: HwAccel,
    sink: Sink,
    stop: &AtomicBool,
    warmup: Duration,
) -> DecodeTotals {
    let _live = LiveDecoderGuard::enter();
    let mut totals = DecodeTotals {
        // A VideoToolbox decoder runs single-threaded (hwaccel rule).
        threads: if hw == HwAccel::VideoToolbox {
            1
        } else {
            threads
        },
        hw_requested: hw == HwAccel::VideoToolbox,
        ..Default::default()
    };
    let count_from = Instant::now() + warmup;
    let mut sink = sink;
    while !stop.load(Ordering::Relaxed) {
        match decode_pass(
            &input,
            threads,
            hw,
            &mut sink,
            stop,
            &mut totals,
            count_from,
        ) {
            Ok(()) => totals.passes += 1,
            Err(error) => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                totals.errors += 1;
                eprintln!("spike-a-video: decode error: {error:#}");
                if totals.decoded_ever == 0 {
                    break;
                }
            }
        }
    }
    match totals.window {
        Some(window) => {
            totals.cpu = thread_cpu_time().saturating_sub(window.thread_cpu);
            totals.process_cpu = process_cpu_time().saturating_sub(window.process_cpu);
            totals.xpc_cpu = window
                .xpc_service_cpu
                .zip(totals.hw_requested.then(videotoolbox_service_cpu).flatten())
                .map(|(before, after)| after.saturating_sub(before));
            totals.wall = window.wall.elapsed();
            totals
        }
        // Stopped before the window began: nothing was measured.
        None => DecodeTotals {
            threads,
            ..Default::default()
        },
    }
}

/// One full pass over the clip: demux, decode, convert, deliver.
fn decode_pass(
    input: &Path,
    threads: usize,
    hw: HwAccel,
    sink: &mut Sink,
    stop: &AtomicBool,
    totals: &mut DecodeTotals,
    count_from: Instant,
) -> anyhow::Result<()> {
    let mut ictx = ffmpeg::format::input(input)?;
    let mut opened = open_video(&mut ictx, threads, hw)?;
    let stream_index = opened.stream_index;
    let seconds_per_tick = opened.seconds_per_tick;
    if totals.hw_error.is_none() {
        totals.hw_error = opened.hw_error.clone();
    }
    totals.hw_engaged_at_open |= opened.hw_engaged_at_open;
    let color = opened.color;
    let mut scaler: Option<scaling::Context> = None;
    let mut bgra = Video::empty();

    for (stream, packet) in ictx.packets() {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if stream.index() != stream_index {
            continue;
        }
        totals.packets += 1;
        let mut stage = Instant::now();
        match opened.decoder.send_packet(&packet) {
            Ok(()) => {}
            Err(error) if is_retryable(&error) => {}
            Err(error) => return Err(error).context("send_packet"),
        }
        loop {
            let mut frame = Video::empty();
            let received = opened.decoder.receive_frame(&mut frame);
            totals.decode_s += stage.elapsed().as_secs_f64();
            match received {
                Ok(()) => {
                    if !emit_frame(
                        &frame,
                        totals,
                        sink,
                        stop,
                        seconds_per_tick,
                        count_from,
                        &mut scaler,
                        &mut bgra,
                        color,
                    )? {
                        return Ok(());
                    }
                    stage = Instant::now();
                }
                Err(error) if is_retryable(&error) => break,
                Err(error) => return Err(error).context("receive_frame"),
            }
        }
    }
    opened.decoder.send_eof().context("send_eof")?;
    // The frame threads still hold a few frames of the clip. They get the same
    // treatment as the others: counted, converted and handed over. Otherwise
    // every loop of the clip would lose its tail, and `--mode decode` would
    // count frames that never went through the conversion.
    let mut stage = Instant::now();
    loop {
        let mut frame = Video::empty();
        let received = opened.decoder.receive_frame(&mut frame);
        totals.decode_s += stage.elapsed().as_secs_f64();
        match received {
            Ok(()) => {
                if !emit_frame(
                    &frame,
                    totals,
                    sink,
                    stop,
                    seconds_per_tick,
                    count_from,
                    &mut scaler,
                    &mut bgra,
                    color,
                )? {
                    return Ok(());
                }
                stage = Instant::now();
            }
            Err(error) if is_retryable(&error) => break,
            Err(error) => return Err(error).context("flush"),
        }
    }
    Ok(())
}

/// Counts one decoded frame, converts it and hands it to the sink.
/// Returns `false` when the sink took its last frame (the UI is gone, or the
/// run was told to stop).
#[allow(clippy::too_many_arguments)]
fn emit_frame(
    frame: &Video,
    totals: &mut DecodeTotals,
    sink: &mut Sink,
    stop: &AtomicBool,
    seconds_per_tick: f64,
    count_from: Instant,
    scaler: &mut Option<scaling::Context>,
    bgra: &mut Video,
    color: ColorInfo,
) -> anyhow::Result<bool> {
    totals.decoded_ever += 1;
    totals.begin_window_if_due(count_from, Instant::now());
    let pts = frame.pts().map_or(0.0, |pts| pts as f64 * seconds_per_tick);
    // Hardware frames are read back to system memory first; that copy is
    // timed apart from the scaler so the result shows what VideoToolbox
    // saves and what its readback costs.
    let readback_ms;
    let software;
    let source = if is_videotoolbox_frame(frame) {
        totals.hw_frames += 1;
        let started = Instant::now();
        software = readback_hw_frame(frame)?;
        readback_ms = millis(started.elapsed());
        &software
    } else {
        totals.sw_frames += 1;
        readback_ms = 0.0;
        frame
    };
    let (sws_ms, pack_ms, image) = convert(scaler, bgra, source, color)?;
    totals.readback.push(readback_ms);
    totals.sws.push(sws_ms);
    totals.pack.push(pack_ms);
    let (blocked, accepted) = sink.deliver(
        DecodedFrame {
            image,
            pts,
            done: Instant::now(),
            sws_ms,
            pack_ms,
            readback_ms,
        },
        stop,
    );
    totals.blocked_s += blocked.as_secs_f64();
    totals.frames += 1;
    Ok(accepted)
}

/// "More input needed" / "no more output" are not errors in the new API.
pub(crate) fn is_retryable(error: &ffmpeg::Error) -> bool {
    match error {
        ffmpeg::Error::Eof => true,
        // AVERROR(EAGAIN) arrives as the positive POSIX code (35 on macOS, 11 on Linux).
        ffmpeg::Error::Other { errno } => *errno == libc::EAGAIN,
        _ => false,
    }
}

/// YUV -> BGRA (`sws`) and packing into GPUI's buffer (`pack`), both timed.
fn convert(
    scaler: &mut Option<scaling::Context>,
    bgra: &mut Video,
    frame: &Video,
    color: ColorInfo,
) -> anyhow::Result<(f64, f64, Arc<RenderImage>)> {
    let (width, height) = (frame.width(), frame.height());
    if scaler.is_none() {
        let mut created = scaling::Context::get(
            frame.format(),
            width,
            height,
            Pixel::BGRA,
            width,
            height,
            ScalingFlags::BILINEAR,
        )
        .context("sws_getContext")?;
        set_ycbcr_matrix(&mut created, color.resolve(frame));
        *scaler = Some(created);
    }
    let started = Instant::now();
    scaler
        .as_mut()
        .context("scaler")?
        .run(frame, bgra)
        .context("sws_scale")?;
    let sws_ms = millis(started.elapsed());

    let started = Instant::now();
    let image = pack(bgra, width, height)?;
    Ok((sws_ms, millis(started.elapsed()), image))
}

/// Tells swscale which YUV matrix and range the frames use.
///
/// swscale defaults to BT.601; feeding it BT.709-tagged HD without this shifts
/// saturated colours. Only SDR is handled: PQ/HLG need a tone-mapping stage
/// that a CPU upload path does not have (see docs/ARCHITECTURE.md).
fn set_ycbcr_matrix(scaler: &mut scaling::Context, color: ColorInfo) {
    use ffmpeg::ffi::{
        SWS_CS_DEFAULT, SWS_CS_ITU709, sws_getCoefficients, sws_setColorspaceDetails,
    };
    // swscale's default table is BT.601; BT.2020 (wide gamut) is out of scope here.
    let table = match color.space {
        Space::BT709 => SWS_CS_ITU709,
        _ => SWS_CS_DEFAULT,
    };
    let full_range_dst = 1;
    let limited = i32::from(color.range != Range::JPEG);
    // SAFETY: sws_getCoefficients returns a static table for a known constant
    // (and the default one for anything else); sws_setColorspaceDetails takes
    // two such tables and scalar knobs.
    let status = unsafe {
        let src = sws_getCoefficients(table);
        let dst = sws_getCoefficients(SWS_CS_DEFAULT);
        sws_setColorspaceDetails(
            scaler.as_mut_ptr(),
            src,
            limited,
            dst,
            full_range_dst,
            0,
            1 << 16,
            1 << 16,
        )
    };
    if status < 0 {
        // This is the one call that makes colours right; do not fail silently.
        eprintln!("spike-a-video: sws_setColorspaceDetails failed ({status}); colours will be off");
    }
}

/// Copies the scaler output into one tight BGRA buffer owned by GPUI.
fn pack(bgra: &Video, width: u32, height: u32) -> anyhow::Result<Arc<RenderImage>> {
    let src = bgra.data(0);
    let stride = bgra.stride(0);
    let row = width as usize * 4;
    let mut bytes = vec![0u8; row * height as usize];
    if stride == row {
        bytes.copy_from_slice(&src[..row * height as usize]);
    } else {
        for y in 0..height as usize {
            let from = y * stride;
            bytes[y * row..(y + 1) * row].copy_from_slice(&src[from..from + row]);
        }
    }
    let image = RgbaImage::from_raw(width, height, bytes).context("packing frame")?;
    Ok(Arc::new(RenderImage::new(SmallVec::from_elem(
        image::Frame::new(image),
        1,
    ))))
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ffmpeg-next hands EAGAIN back as the *positive* POSIX code. Reading it
    /// as the negative AVERROR would turn "needs more input" into a failure.
    #[test]
    fn only_eagain_and_eof_are_retryable() {
        assert!(is_retryable(&ffmpeg::Error::Eof));
        assert!(is_retryable(&ffmpeg::Error::Other {
            errno: libc::EAGAIN
        }));
        assert!(!is_retryable(&ffmpeg::Error::Other {
            errno: -libc::EAGAIN
        }));
        assert!(!is_retryable(&ffmpeg::Error::Other {
            errno: libc::EINVAL
        }));
    }
}

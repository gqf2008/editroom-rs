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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use ffmpeg_next as ffmpeg;
use ffmpeg_next::codec::threading;
use ffmpeg_next::format::Pixel;
use ffmpeg_next::frame::Video;
use ffmpeg_next::software::scaling::{self, flag::Flags as ScalingFlags};
use gpui::RenderImage;
use image::RgbaImage;
use smallvec::SmallVec;

use crate::args::{Args, Mode};
use crate::stats::Samples;
use crate::sysinfo::{process_cpu_time, thread_cpu_time};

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
}

#[derive(Debug, Clone, Copy)]
struct WindowStart {
    wall: Instant,
    thread_cpu: Duration,
    process_cpu: Duration,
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
        });
        self.frames = 0;
        self.packets = 0;
        self.decode_s = 0.0;
        self.sws = Samples::default();
        self.pack = Samples::default();
        self.blocked_s = 0.0;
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
        // Only the headless mode is measured over the decoder's own totals;
        // the windowed modes measure from their first painted frame.
        let warmup = match args.mode {
            Mode::Decode => Duration::from_secs_f64(args.warmup),
            _ => Duration::ZERO,
        };
        let handle = std::thread::Builder::new()
            .name("spike-a-decode".into())
            .spawn(move || decode_loop(input, threads, sink, &thread_stop, warmup))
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

fn decode_loop(
    input: PathBuf,
    threads: usize,
    sink: Sink,
    stop: &AtomicBool,
    warmup: Duration,
) -> DecodeTotals {
    let mut totals = DecodeTotals {
        threads,
        ..Default::default()
    };
    let count_from = Instant::now() + warmup;
    let mut sink = sink;
    while !stop.load(Ordering::Relaxed) {
        match decode_pass(&input, threads, &mut sink, stop, &mut totals, count_from) {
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
    sink: &mut Sink,
    stop: &AtomicBool,
    totals: &mut DecodeTotals,
    count_from: Instant,
) -> anyhow::Result<()> {
    let mut ictx = ffmpeg::format::input(input)?;
    let stream = ictx
        .streams()
        .best(ffmpeg::media::Type::Video)
        .context("no video stream")?;
    let stream_index = stream.index();
    let time_base = stream.time_base();
    let seconds_per_tick = f64::from(time_base.0) / f64::from(time_base.1);
    let mut context =
        ffmpeg::codec::Context::from_parameters(stream.parameters()).context("codec parameters")?;
    // `..Default::default()` only carries a field on FFmpeg older than 6.
    #[allow(clippy::needless_update)]
    let threading = threading::Config {
        kind: threading::Type::Frame,
        count: threads,
        ..Default::default()
    };
    context.set_threading(threading);
    let mut decoder = context.decoder().video().context("open decoder")?;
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
        match decoder.send_packet(&packet) {
            Ok(()) => {}
            Err(error) if is_retryable(&error) => {}
            Err(error) => return Err(error).context("send_packet"),
        }
        loop {
            let mut frame = Video::empty();
            let received = decoder.receive_frame(&mut frame);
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
    decoder.send_eof().context("send_eof")?;
    // The frame threads still hold a few frames of the clip. They get the same
    // treatment as the others: counted, converted and handed over. Otherwise
    // every loop of the clip would lose its tail, and `--mode decode` would
    // count frames that never went through the conversion.
    let mut stage = Instant::now();
    loop {
        let mut frame = Video::empty();
        let received = decoder.receive_frame(&mut frame);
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
) -> anyhow::Result<bool> {
    totals.decoded_ever += 1;
    totals.begin_window_if_due(count_from, Instant::now());
    let pts = frame.pts().map_or(0.0, |pts| pts as f64 * seconds_per_tick);
    let (sws_ms, pack_ms, image) = convert(scaler, bgra, frame)?;
    totals.sws.push(sws_ms);
    totals.pack.push(pack_ms);
    let (blocked, accepted) = sink.deliver(
        DecodedFrame {
            image,
            pts,
            done: Instant::now(),
            sws_ms,
            pack_ms,
        },
        stop,
    );
    totals.blocked_s += blocked.as_secs_f64();
    totals.frames += 1;
    Ok(accepted)
}

/// "More input needed" / "no more output" are not errors in the new API.
fn is_retryable(error: &ffmpeg::Error) -> bool {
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
        set_ycbcr_matrix(&mut created, frame);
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
fn set_ycbcr_matrix(scaler: &mut scaling::Context, frame: &Video) {
    use ffmpeg::color::Space;
    use ffmpeg::ffi::{
        SWS_CS_DEFAULT, SWS_CS_ITU709, sws_getCoefficients, sws_setColorspaceDetails,
    };
    // swscale's default table is BT.601; BT.2020 (wide gamut) is out of scope here.
    let table = match frame.color_space() {
        Space::BT709 => SWS_CS_ITU709,
        _ => SWS_CS_DEFAULT,
    };
    let full_range_dst = 1;
    let limited = i32::from(frame.color_range() != ffmpeg::color::Range::JPEG);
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

//! Headless modes added for the hardware-decode spike: seek and
//! multi-stream. They reuse `decoder::open_video` so the software and
//! VideoToolbox paths are opened exactly as in the decode/render modes.
//!
//! - `seek`: demux seek + decoder flush + decode until the frame at or after
//!   each target is available. Measures both the seek call itself and the
//!   time to reach the target frame (what exact scrubbing pays). Targets are
//!   spread over the clip and shuffled with a fixed seed, so runs repeat and
//!   consecutive seeks usually jump forwards and backwards.
//! - `multi`: N independent decoders (one thread each, own file handle and
//!   decoder context) decode concurrently for the measured window. Reports
//!   per-stream frames, aggregate throughput, process CPU, the sum of the
//!   decoder threads' CPU and any open/decode errors (the hardware session
//!   limit shows up here as errors on the streams past it).

use std::path::Path;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use ffmpeg_next as ffmpeg;
use ffmpeg_next::frame::Video;

use crate::args::{Args, HwAccel};
use crate::decoder::{is_retryable, is_videotoolbox_frame, live_decoder_threads, open_video};
use crate::stats::Samples;
use crate::sysinfo::{process_cpu_time, thread_cpu_time, videotoolbox_service_cpu};

// ---- seek ----------------------------------------------------------------

/// Everything `--mode seek` accumulated.
#[derive(Default)]
pub struct SeekTotals {
    pub targets: usize,
    pub failures: u64,
    /// Seeks whose first decoded frame was already past the target (an
    /// open-GOP CRA landing after it, or a demuxer seeking onwards).
    pub uncovered: u64,
    pub frames_decoded: u64,
    /// Demux seek call + `avcodec_flush_buffers`, per seek.
    pub seek_call: Samples,
    /// From the seek call to the first frame with pts >= target, per seek.
    pub reach: Samples,
    pub hw_error: Option<String>,
    pub hw_engaged_at_open: bool,
    pub hw_frames: u64,
    pub sw_frames: u64,
    /// Process CPU over the timed seeks (after warm-up).
    pub process_cpu: Duration,
    /// Wall time of the timed seeks.
    pub wall: Duration,
    /// CPU of the system's VTDecoderXPCService processes over the timed seeks.
    pub xpc_cpu: Option<Duration>,
    /// Pipeline decoder threads (`Decoder::spawn`) seen alive around the
    /// timed seeks: must be 0 (seek opens its own decoder, nothing else
    /// may decode the file at the same time).
    pub background_decoders: usize,
}

struct OneSeek {
    seek_call: Duration,
    reach: Duration,
    frames: u64,
    hw_frames: u64,
    sw_frames: u64,
    uncovered: bool,
    error: Option<String>,
}

/// Seeks to `target_s` and decodes until a frame with pts >= target is
/// produced. A hardware frame is counted when it comes back on the
/// VideoToolbox surface (no readback is done here: this mode measures the
/// seek/decode path, not colour conversion).
fn seek_and_decode(
    ictx: &mut ffmpeg::format::context::Input,
    opened: &mut crate::decoder::OpenVideo,
    target_s: f64,
    fps: f64,
) -> OneSeek {
    let mut out = OneSeek {
        seek_call: Duration::ZERO,
        reach: Duration::ZERO,
        frames: 0,
        hw_frames: 0,
        sw_frames: 0,
        uncovered: false,
        error: None,
    };
    let micros = (target_s.max(0.0) * 1_000_000.0).round() as i64;
    let started = Instant::now();
    // Backward seek: avformat lands on a keyframe at or before the target.
    if let Err(error) = ictx.seek(micros, ..micros) {
        out.error = Some(format!("seek: {error}"));
        out.reach = started.elapsed();
        return out;
    }
    opened.decoder.flush();
    out.seek_call = started.elapsed();

    let mut first_pts: Option<f64> = None;
    let mut reached = false;
    'decode: while !reached {
        let mut saw_packet = false;
        for (stream, packet) in ictx.packets() {
            if stream.index() != opened.stream_index {
                continue;
            }
            saw_packet = true;
            match opened.decoder.send_packet(&packet) {
                Ok(()) => {}
                Err(error) if is_retryable(&error) => {}
                Err(error) => {
                    out.error = Some(format!("send_packet: {error}"));
                    return out;
                }
            }
            loop {
                let mut frame = Video::empty();
                match opened.decoder.receive_frame(&mut frame) {
                    Ok(()) => {
                        out.frames += 1;
                        if is_videotoolbox_frame(&frame) {
                            out.hw_frames += 1;
                        } else {
                            out.sw_frames += 1;
                        }
                        let pts = frame
                            .pts()
                            .map_or(0.0, |pts| pts as f64 * opened.seconds_per_tick);
                        first_pts.get_or_insert(pts);
                        if pts + 1e-6 >= target_s {
                            out.reach = started.elapsed();
                            reached = true;
                            break 'decode;
                        }
                    }
                    Err(error) if is_retryable(&error) => break,
                    Err(error) => {
                        out.error = Some(format!("receive_frame: {error}"));
                        return out;
                    }
                }
            }
        }
        if !saw_packet {
            break;
        }
    }
    if !reached {
        out.reach = started.elapsed();
        out.error = Some("end of stream before the target".to_owned());
    }
    // If the very first frame decoded after the seek starts later than one
    // frame past the target, the target itself was skipped (an open-GOP CRA
    // whose pts lies after the target, say). Closed-GOP streams land on the
    // keyframe at or before the target and decode forward through it.
    let tolerance = if fps > 0.0 { 1.0 / fps + 0.002 } else { 0.05 };
    if let Some(first) = first_pts
        && first > target_s + tolerance
    {
        out.uncovered = true;
    }
    out
}

/// `--seeks` targets: spread uniformly over `[0.25, duration - 0.25]` and
/// shuffled with a fixed-seed LCG (repeatable across runs; consecutive seeks
/// jump forwards and backwards).
fn seek_targets(seeks: usize, duration_s: f64) -> Vec<f64> {
    let span = if duration_s > 1.0 { duration_s } else { 10.0 };
    let first = 0.25f64;
    let last = (span - 0.25).max(first);
    let mut targets: Vec<f64> = (0..seeks)
        .map(|index| first + (index as f64 + 0.5) / seeks as f64 * (last - first))
        .collect();
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    for index in (1..targets.len()).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let swap = ((state >> 33) as usize) % (index + 1);
        targets.swap(index, swap);
    }
    targets
}

/// Runs `--mode seek`: `--seeks` shuffled targets across the clip.
pub fn run_seek(args: &Args, path: &Path, duration_s: f64, fps: f64) -> anyhow::Result<SeekTotals> {
    let hw = args.hwaccel;
    let mut totals = SeekTotals {
        targets: args.seeks,
        ..Default::default()
    };
    let mut ictx = ffmpeg::format::input(path)?;
    let mut opened = open_video(&mut ictx, args.threads, hw)?;
    totals.hw_error = opened.hw_error.clone();
    totals.hw_engaged_at_open = opened.hw_engaged_at_open;

    let targets = seek_targets(args.seeks, duration_s);

    // Warm-up: one untimed seek near the start settles codec/extradata and
    // the hardware session before any number is taken.
    let _ = seek_and_decode(&mut ictx, &mut opened, 0.125, fps);

    let background_before = live_decoder_threads();
    let cpu_before = process_cpu_time();
    let xpc_before = (hw == HwAccel::VideoToolbox)
        .then(videotoolbox_service_cpu)
        .flatten();
    let started = Instant::now();
    for &target in &targets {
        let one = seek_and_decode(&mut ictx, &mut opened, target, fps);
        totals.frames_decoded += one.frames;
        totals.hw_frames += one.hw_frames;
        totals.sw_frames += one.sw_frames;
        totals.uncovered += u64::from(one.uncovered);
        if let Some(error) = one.error {
            totals.failures += 1;
            eprintln!("spike-a-video: seek to {target:.2}s: {error}");
            continue;
        }
        totals.seek_call.push(millis(one.seek_call));
        totals.reach.push(millis(one.reach));
    }
    totals.wall = started.elapsed();
    totals.background_decoders = background_before.max(live_decoder_threads());
    debug_assert_eq!(
        totals.background_decoders, 0,
        "a pipeline decoder thread ran during --mode seek"
    );
    totals.process_cpu = process_cpu_time().saturating_sub(cpu_before);
    totals.xpc_cpu = xpc_before
        .zip(
            (hw == HwAccel::VideoToolbox)
                .then(videotoolbox_service_cpu)
                .flatten(),
        )
        .map(|(before, after)| after.saturating_sub(before));
    Ok(totals)
}

// ---- multi-stream --------------------------------------------------------

/// Everything `--mode multi` accumulated.
#[derive(Default)]
pub struct MultiTotals {
    pub streams: usize,
    /// Wall time of the measured window (the main thread's sleeps).
    pub window_s: f64,
    pub per_stream_frames: Vec<u64>,
    pub per_stream_errors: Vec<String>,
    pub streams_ok: usize,
    pub frames: u64,
    /// Sum of `send_packet` + `receive_frame` time over the measured-window
    /// frames (all streams).
    pub decode_s: f64,
    /// Sum of the decoder threads' CPU time over the window.
    pub thread_cpu: Duration,
    /// Whole-process CPU over the window (includes VideoToolbox's own
    /// threads; on macOS hardware decode may also run outside the process).
    pub process_cpu: Duration,
    /// Wall time the process CPU was sampled over.
    pub window_wall: Duration,
    /// CPU of the system's VTDecoderXPCService processes over that window.
    pub xpc_cpu: Option<Duration>,
    /// Pipeline decoder threads (`Decoder::spawn`) seen alive around the
    /// window: must be 0 — exactly `streams` decoders may run.
    pub background_decoders: usize,
    /// Any worker's decoder already reported a hardware pixel format at
    /// open time (`sw_pix_fmt != NONE`; VideoToolbox normally decides on
    /// the first frame, so this is usually false).
    pub hw_engaged_at_open: bool,
    pub hw_error: Option<String>,
    pub hw_frames: u64,
    pub sw_frames: u64,
    /// Number of passes over the clip all streams together started.
    pub passes: u64,
}

#[derive(Default)]
struct StreamResult {
    frames: u64,
    decode_s: f64,
    thread_cpu: Duration,
    hw_engaged_at_open: bool,
    hw_frames: u64,
    sw_frames: u64,
    hw_error: Option<String>,
    error: Option<String>,
    passes: u64,
}

fn multi_worker(
    path: &Path,
    threads: usize,
    hw: HwAccel,
    warmup: Duration,
    seconds: Duration,
    barrier: &Barrier,
) -> StreamResult {
    let mut result = StreamResult::default();
    barrier.wait();
    let start = Instant::now();
    let measure_from = start + warmup;
    let measure_until = measure_from + seconds;
    let mut cpu_at_window_start: Option<Duration> = None;
    'passes: while Instant::now() < measure_until {
        let mut ictx = match ffmpeg::format::input(path) {
            Ok(input) => input,
            Err(error) => {
                result.error = Some(format!("open: {error}"));
                break;
            }
        };
        let mut opened = match open_video(&mut ictx, threads, hw) {
            Ok(opened) => opened,
            Err(error) => {
                result.error = Some(format!("decoder: {error}"));
                break;
            }
        };
        result.passes += 1;
        result.hw_engaged_at_open |= opened.hw_engaged_at_open;
        if result.hw_error.is_none() {
            result.hw_error = opened.hw_error.clone();
        }
        for (stream, packet) in ictx.packets() {
            if Instant::now() >= measure_until {
                break 'passes;
            }
            if stream.index() != opened.stream_index {
                continue;
            }
            let stage = Instant::now();
            match opened.decoder.send_packet(&packet) {
                Ok(()) => {}
                Err(error) if is_retryable(&error) => {}
                Err(error) => {
                    result.error = Some(format!("send_packet: {error}"));
                    break 'passes;
                }
            }
            loop {
                let mut frame = Video::empty();
                let received = opened.decoder.receive_frame(&mut frame);
                let took = stage.elapsed().as_secs_f64();
                match received {
                    Ok(()) => {
                        let at = Instant::now();
                        if at >= measure_until {
                            break 'passes;
                        }
                        if at >= measure_from {
                            if cpu_at_window_start.is_none() {
                                cpu_at_window_start = Some(thread_cpu_time());
                            }
                            result.frames += 1;
                            result.decode_s += took;
                            if is_videotoolbox_frame(&frame) {
                                result.hw_frames += 1;
                            } else {
                                result.sw_frames += 1;
                            }
                        }
                    }
                    Err(error) if is_retryable(&error) => break,
                    Err(error) => {
                        result.error = Some(format!("receive_frame: {error}"));
                        break 'passes;
                    }
                }
            }
        }
        // Flush whatever the decoder still holds at the end of the clip.
        if let Err(error) = opened.decoder.send_eof() {
            result.error = Some(format!("send_eof: {error}"));
            break;
        }
        loop {
            let mut frame = Video::empty();
            match opened.decoder.receive_frame(&mut frame) {
                Ok(()) => {
                    let at = Instant::now();
                    if at >= measure_until {
                        break 'passes;
                    }
                    if at >= measure_from {
                        if cpu_at_window_start.is_none() {
                            cpu_at_window_start = Some(thread_cpu_time());
                        }
                        result.frames += 1;
                        if is_videotoolbox_frame(&frame) {
                            result.hw_frames += 1;
                        } else {
                            result.sw_frames += 1;
                        }
                    }
                }
                Err(error) if is_retryable(&error) => break,
                Err(error) => {
                    result.error = Some(format!("flush: {error}"));
                    break 'passes;
                }
            }
        }
    }
    if let Some(first) = cpu_at_window_start {
        result.thread_cpu = thread_cpu_time().saturating_sub(first);
    }
    result
}

/// Runs `--mode multi`: `--streams` decoder threads for `--warmup` then
/// `--seconds`.
pub fn run_multi(args: &Args, path: &Path) -> anyhow::Result<MultiTotals> {
    let hw = args.hwaccel;
    let streams = args.streams;
    let warmup = Duration::from_secs_f64(args.warmup);
    let window = Duration::from_secs_f64(args.seconds);
    let background_before = live_decoder_threads();
    let barrier = Arc::new(Barrier::new(streams + 1));
    let mut handles = Vec::with_capacity(streams);
    for _ in 0..streams {
        let path = path.to_path_buf();
        let barrier = Arc::clone(&barrier);
        let threads = args.threads;
        handles.push(
            std::thread::Builder::new()
                .name("spike-a-multi".into())
                .spawn(move || multi_worker(&path, threads, hw, warmup, window, &barrier))
                .context("spawning a multi-stream decoder thread")?,
        );
    }
    barrier.wait();
    std::thread::sleep(warmup);
    let cpu_before = process_cpu_time();
    let xpc_before = (hw == HwAccel::VideoToolbox)
        .then(videotoolbox_service_cpu)
        .flatten();
    let started = Instant::now();
    std::thread::sleep(window);
    let window_wall = started.elapsed();
    let process_cpu = process_cpu_time().saturating_sub(cpu_before);
    let xpc_cpu = xpc_before
        .zip(
            (hw == HwAccel::VideoToolbox)
                .then(videotoolbox_service_cpu)
                .flatten(),
        )
        .map(|(before, after)| after.saturating_sub(before));

    let mut totals = MultiTotals {
        streams,
        window_s: args.seconds,
        window_wall,
        process_cpu,
        xpc_cpu,
        ..Default::default()
    };
    for handle in handles {
        match handle.join() {
            Ok(result) => {
                totals.per_stream_frames.push(result.frames);
                totals.frames += result.frames;
                totals.decode_s += result.decode_s;
                totals.thread_cpu += result.thread_cpu;
                totals.hw_engaged_at_open |= result.hw_engaged_at_open;
                totals.hw_frames += result.hw_frames;
                totals.sw_frames += result.sw_frames;
                totals.passes += result.passes;
                if totals.hw_error.is_none() {
                    totals.hw_error = result.hw_error;
                }
                match result.error {
                    Some(error) => totals.per_stream_errors.push(error),
                    None => totals.streams_ok += 1,
                }
            }
            Err(_) => totals
                .per_stream_errors
                .push("decoder thread panicked".to_owned()),
        }
    }
    totals.background_decoders = background_before.max(live_decoder_threads());
    debug_assert_eq!(
        totals.background_decoders, 0,
        "a pipeline decoder thread ran during --mode multi"
    );
    Ok(totals)
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_targets_are_spread_and_repeatable() {
        let targets = seek_targets(20, 10.0);
        assert_eq!(targets.len(), 20);
        assert!(targets.iter().all(|t| (0.25..=9.75).contains(t)));
        assert_eq!(targets, seek_targets(20, 10.0), "fixed seed: repeatable");
        let sorted = {
            let mut copy = targets.clone();
            copy.sort_by(f64::total_cmp);
            copy
        };
        assert_ne!(targets, sorted, "targets are shuffled, not ascending");
        assert!(sorted[0] < 1.0 && sorted[19] > 9.0, "covers the clip");
    }

    #[test]
    fn a_tiny_duration_still_gives_valid_targets() {
        let targets = seek_targets(3, 0.0);
        assert_eq!(targets.len(), 3);
        assert!(targets.iter().all(|t| t.is_finite() && *t >= 0.25));
    }
}

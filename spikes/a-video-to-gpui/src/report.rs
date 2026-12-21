//! The result row: one human-readable block and one `RESULT_JSON` line.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use crate::args::{Args, HwAccel, Mode, size_name};
use crate::decoder::{DecodeTotals, Probe};
use crate::modes::{MultiTotals, SeekTotals};
use crate::stats::{Samples, Summary};
use crate::sysinfo;
use crate::view::{Environment, FrameSamples, Outcome};

/// Mode-specific totals for the headless `seek` and `multi` modes.
pub enum Extra {
    None,
    Seek(SeekTotals),
    Multi(MultiTotals),
}

/// Everything one run measured.
pub struct Report {
    extra: Extra,
    /// Whole-life peak RSS (`getrusage`), MiB — see `sysinfo::peak_rss_mib`.
    peak_rss_mib: f64,
    args: Args,
    probe: Option<Probe>,
    env: Environment,
    /// Wall time the window was measured for.
    measured_s: f64,
    vsyncs: u64,
    shown: u64,
    dropped: u64,
    dropped_window: u64,
    received: u64,
    samples: FrameSamples,
    decode: DecodeTotals,
    /// Process CPU over the measured window, one core = 100 %.
    cpu_process_pct: f64,
    /// The same divided by the machine's logical CPUs.
    cpu_machine_pct: f64,
    /// CPU of the thread that calls libavcodec (demux, sws, pack), one core = 100 %.
    /// `None` where the platform gives the spike no per-thread CPU clock.
    cpu_decoder_pct: Option<f64>,
    logical_cpus: usize,
    /// Time from process start to the first frame painted (GUI modes).
    first_frame_ms: Option<f64>,
    /// Timer grid of a paced `offscreen` run, 0 = unpaced.
    pace_fps: f64,
    /// Paced runs: ticks that fell due while the previous frame was still being produced.
    missed: u64,
    /// Paced runs: ticks the timer delivered more than a quarter period late.
    late_ticks: u64,
    /// No frame was ever painted.
    never_painted: bool,
    /// CPU of the system's VTDecoderXPCService processes over the window.
    xpc_cpu: Option<Duration>,
    xpc_wall: Option<Duration>,
}

/// What the hardware-backend check learned from a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwVerdict {
    /// Software was requested, or hardware frames were really decoded.
    Engaged,
    /// Hardware was requested, frames were decoded, all in software.
    Fallback,
    /// The VideoToolbox device context could not be created or attached.
    SetupFailed,
    /// Hardware was requested but no frames were decoded at all (the mode
    /// failed for a reason other than the backend): not a hardware fallback.
    NoFrames,
}

/// Classifies a run from its hardware counters. Only `Fallback` and
/// `SetupFailed` mean the requested hardware backend did not engage.
pub fn hw_verdict(requested: bool, hw_error: bool, hw_frames: u64, sw_frames: u64) -> HwVerdict {
    if !requested {
        return HwVerdict::Engaged;
    }
    if hw_error {
        return HwVerdict::SetupFailed;
    }
    if hw_frames > 0 {
        return HwVerdict::Engaged;
    }
    if sw_frames > 0 {
        return HwVerdict::Fallback;
    }
    HwVerdict::NoFrames
}

fn hw_failed_verdict(verdict: HwVerdict) -> bool {
    matches!(verdict, HwVerdict::Fallback | HwVerdict::SetupFailed)
}

impl HwVerdict {
    fn name(self) -> &'static str {
        match self {
            Self::Engaged => "engaged",
            Self::Fallback => "fallback",
            Self::SetupFailed => "setup-failed",
            Self::NoFrames => "no-frames",
        }
    }
}

impl Report {
    /// Puts the pieces of one run together. `window` is `None` for `--mode decode`.
    pub fn new(
        args: Args,
        probe: Option<Probe>,
        window: Option<Outcome>,
        decode: DecodeTotals,
        extra: Extra,
        started: Instant,
    ) -> Self {
        let logical_cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        let view_xpc = window.as_ref().and_then(|outcome| outcome.xpc_cpu);
        let view_wall = window
            .as_ref()
            .and_then(|outcome| outcome.cpu_window)
            .map(|(_, wall)| wall);
        let headless_env = Environment {
            scale_factor: 0.0,
            refresh_hz: None,
            canvas_px: (0, 0),
            window_active_ratio: None,
            timed_out: false,
        };
        let (
            env,
            measured_s,
            vsyncs,
            shown,
            dropped,
            dropped_window,
            received,
            samples,
            cpu_process_pct,
            first_frame_ms,
            never_painted,
            pace_fps,
            missed,
            late_ticks,
        ) = match window {
            // GUI modes: the window counts from the first counted paint to its end.
            Some(outcome) => {
                let measured = Duration::from_secs_f64(outcome.measured_s);
                let (cpu, wall) = outcome.cpu_window.unwrap_or((Duration::ZERO, measured));
                (
                    outcome.env,
                    outcome.measured_s,
                    outcome.vsyncs,
                    outcome.shown,
                    outcome.dropped,
                    outcome.dropped_window,
                    outcome.received,
                    outcome.samples,
                    pct(cpu, wall),
                    outcome.first_paint.map(|at| ms(at - started)),
                    outcome.first_paint.is_none(),
                    outcome.pace_fps,
                    outcome.missed,
                    outcome.late_ticks,
                )
            }
            // Headless: the decoder's own measured window, which starts
            // `--warmup` after it does (same rule as the windowed modes).
            None => (
                headless_env,
                decode.wall.as_secs_f64(),
                0,
                decode.frames,
                0,
                0,
                decode.frames,
                FrameSamples::default(),
                pct(decode.process_cpu, decode.wall),
                None,
                false,
                0.0,
                0,
                0,
            ),
        };
        let (xpc_cpu, xpc_wall) = match &extra {
            Extra::Seek(seek) => (seek.xpc_cpu, Some(seek.wall)),
            Extra::Multi(multi) => (multi.xpc_cpu, Some(multi.window_wall)),
            Extra::None => (view_xpc.or(decode.xpc_cpu), view_wall.or(Some(decode.wall))),
        };
        Self {
            extra,
            xpc_cpu,
            xpc_wall,
            peak_rss_mib: sysinfo::peak_rss_mib(),
            probe,
            env,
            measured_s,
            vsyncs,
            shown,
            dropped,
            dropped_window,
            received,
            samples,
            cpu_process_pct,
            cpu_machine_pct: cpu_process_pct / logical_cpus as f64,
            cpu_decoder_pct: sysinfo::THREAD_CPU_TIME_AVAILABLE
                .then(|| pct(decode.cpu, decode.wall)),
            logical_cpus,
            first_frame_ms,
            pace_fps,
            missed,
            late_ticks,
            never_painted,
            decode,
            args,
        }
    }

    /// CPU milliseconds per frame shown.
    fn cpu_ms_per_frame(&self) -> f64 {
        if self.shown > 0 && self.measured_s > 0.0 {
            self.cpu_process_pct * 10.0 * self.measured_s / self.shown as f64
        } else {
            0.0
        }
    }

    /// Drop rate of playback over the measured window: frames superseded
    /// before display divided by (shown + those).
    fn drop_rate_pct(&self) -> f64 {
        let due = self.shown + self.dropped_window;
        if due > 0 {
            self.dropped_window as f64 / due as f64 * 100.0
        } else {
            0.0
        }
    }

    fn display_fps(&self) -> f64 {
        if self.measured_s > 0.0 {
            self.shown as f64 / self.measured_s
        } else {
            0.0
        }
    }

    fn vsync_fps(&self) -> f64 {
        if self.measured_s > 0.0 {
            self.vsyncs as f64 / self.measured_s
        } else {
            0.0
        }
    }

    /// What the decoder thread's CPU figure covers, in prose and for the JSON.
    /// Windowed modes count the thread over its whole life, warm-up included;
    /// headless, over its measured window.
    fn decoder_thread_scope(&self) -> (&'static str, &'static str) {
        if self.args.mode.needs_window() {
            (
                "over its whole life, warm-up included",
                "decoder thread, whole life",
            )
        } else {
            (
                "over the measured window",
                "decoder thread, measured window",
            )
        }
    }

    /// Ticks of a paced run that showed the previous frame again.
    fn repeats(&self) -> u64 {
        self.vsyncs.saturating_sub(self.shown)
    }

    /// Scaler samples of the frames on screen (GUI) or of all frames (headless).
    fn sws(&self) -> &crate::stats::Samples {
        if self.samples.sws.summary().n > 0 {
            &self.samples.sws
        } else {
            &self.decode.sws
        }
    }

    fn pack(&self) -> &crate::stats::Samples {
        if self.samples.pack.summary().n > 0 {
            &self.samples.pack
        } else {
            &self.decode.pack
        }
    }

    fn decoded_fps(&self) -> f64 {
        let wall = self.decode.wall.as_secs_f64();
        if wall > 0.0 {
            self.decode.frames as f64 / wall
        } else {
            0.0
        }
    }

    fn decode_ms_per_frame(&self) -> f64 {
        if self.decode.frames > 0 {
            self.decode.decode_s * 1000.0 / self.decode.frames as f64
        } else {
            0.0
        }
    }

    fn blocked_pct(&self) -> f64 {
        let wall = self.decode.wall.as_secs_f64();
        if wall > 0.0 {
            self.decode.blocked_s * 100.0 / wall
        } else {
            0.0
        }
    }

    pub fn timed_out(&self) -> bool {
        self.env.timed_out
    }

    fn hw_requested(&self) -> bool {
        self.args.hwaccel == HwAccel::VideoToolbox
    }

    fn hw_frames(&self) -> u64 {
        match &self.extra {
            Extra::Seek(seek) => seek.hw_frames,
            Extra::Multi(multi) => multi.hw_frames,
            Extra::None => self.decode.hw_frames,
        }
    }

    fn sw_frames(&self) -> u64 {
        match &self.extra {
            Extra::Seek(seek) => seek.sw_frames,
            Extra::Multi(multi) => multi.sw_frames,
            Extra::None => self.decode.sw_frames,
        }
    }

    fn hw_error(&self) -> Option<&str> {
        match &self.extra {
            Extra::Seek(seek) => seek.hw_error.as_deref(),
            Extra::Multi(multi) => multi.hw_error.as_deref(),
            Extra::None => self.decode.hw_error.as_deref(),
        }
    }

    fn hw_engaged_at_open(&self) -> bool {
        match &self.extra {
            Extra::Seek(seek) => seek.hw_engaged_at_open,
            Extra::Multi(multi) => multi.hw_engaged_at_open,
            Extra::None => self.decode.hw_engaged_at_open,
        }
    }

    /// True when hardware was requested and hardware frames really came
    /// back. A silent fallback to software is not hardware.
    fn hw_engaged(&self) -> bool {
        self.hw_requested() && self.hw_frames() > 0
    }

    fn hw_verdict(&self) -> HwVerdict {
        hw_verdict(
            self.hw_requested(),
            self.hw_error().is_some(),
            self.hw_frames(),
            self.sw_frames(),
        )
    }

    /// Hardware was asked for but never engaged (or failed): the run must
    /// not print numbers that would read as hardware measurements.
    /// Decoding nothing at all (e.g. every seek failed) is not a hardware
    /// fallback and must not be classified as exit 3.
    pub fn hw_failed(&self) -> bool {
        hw_failed_verdict(self.hw_verdict())
    }

    /// CPU of the system's VTDecoderXPCService processes over the same
    /// window, one core = 100 %. `None` when no service process was seen.
    fn xpc_cpu_pct(&self) -> Option<f64> {
        let cpu = self.xpc_cpu?;
        let wall = self.xpc_wall?;
        if wall.as_secs_f64() > 0.0 {
            Some(pct(cpu, wall))
        } else {
            None
        }
    }

    /// Hardware readback samples of the frames shown (GUI) or decoded
    /// (headless); 0-length for software runs.
    fn readback(&self) -> &Samples {
        if self.samples.readback.summary().n > 0 {
            &self.samples.readback
        } else {
            &self.decode.readback
        }
    }

    pub fn never_painted(&self) -> bool {
        self.never_painted
    }

    pub fn print(&self) {
        let line = |name: &str, s: Summary| {
            println!(
                "{name:<18}{:>7}{:>9.2}{:>9.2}{:>9.2}{:>9.2}{:>9.2}",
                s.n, s.mean, s.p50, s.p95, s.p99, s.max
            );
        };
        println!(
            "== spike-a-video · {} · {} ==",
            self.args.mode.name(),
            self.args.label
        );
        for fact in sysinfo::machine_lines() {
            println!("machine: {fact}");
        }
        if let Some(probe) = &self.probe {
            println!(
                "clip:    {} ({}) {}x{} {} @{:.2} fps, {:.2} s, {} frames, {} kbps",
                probe.codec,
                probe.profile,
                probe.width,
                probe.height,
                probe.pix_fmt,
                probe.fps,
                probe.duration_s,
                probe.frames,
                probe.bit_rate_kbps
            );
        }
        if self.args.mode.needs_window() {
            println!(
                "window:  scale {}x, canvas {} px, refresh {} Hz, window active {}",
                self.env.scale_factor,
                size_name(self.env.canvas_px),
                self.env
                    .refresh_hz
                    .map_or("?".to_string(), |hz| format!("{hz:.1}")),
                self.env
                    .window_active_ratio
                    .map_or("n/a".to_string(), |ratio| format!("{:.0}%", ratio * 100.0)),
            );
        }
        if self.hw_requested() {
            println!(
                "hw:      videotoolbox requested, {} ({} hardware frames, {} software frames; open-time hw format: {}; reason: {})",
                match self.hw_verdict() {
                    HwVerdict::Engaged if self.hw_requested() => "ENGAGED",
                    HwVerdict::Engaged => "n/a",
                    HwVerdict::Fallback | HwVerdict::SetupFailed => "NOT ENGAGED",
                    HwVerdict::NoFrames => "NO FRAMES DECODED (not a hardware fallback)",
                },
                self.hw_frames(),
                self.sw_frames(),
                if self.hw_engaged_at_open() {
                    "yes"
                } else {
                    "no"
                },
                self.hw_error().unwrap_or("none"),
            );
        } else {
            println!(
                "hw:      software ({} frames decoded in system memory)",
                self.sw_frames()
            );
        }
        println!(
            "rss:     peak {:.0} MiB (whole process lifetime, getrusage)",
            self.peak_rss_mib
        );
        if self.hw_requested() {
            match self.xpc_cpu_pct() {
                Some(value) => println!(
                    "xpc_cpu_pct       {value:.1}   (VTDecoderXPCService system processes over the same window, one core = 100%; shared service, approximate; the process CPU above excludes it)"
                ),
                None => {
                    println!("xpc_cpu_pct       n/a     (no VTDecoderXPCService process observed)")
                }
            }
        }
        match &self.extra {
            Extra::Seek(seek) => {
                self.print_seek(seek);
                return;
            }
            Extra::Multi(multi) => {
                self.print_multi(multi);
                return;
            }
            Extra::None => {}
        }
        println!(
            "run:     warm-up {:.1} s, measured {:.2} s, frame threads {}, queue {}",
            self.args.warmup,
            self.measured_s,
            if self.decode.threads == 0 {
                "auto".to_string()
            } else {
                self.decode.threads.to_string()
            },
            self.args.queue,
        );
        println!("{:-<80}", "");
        if self.never_painted {
            println!(
                "NO FRAMES PAINTED: the window never painted one. GPUI pauses a window's display link while it is occluded (session locked, display asleep, window covered)."
            );
        }
        if self.pace_fps > 0.0 {
            println!(
                "paced_fps         {:.2}   ({} different frames shown in {:.2} s: emulated playback on a {:.0} Hz grid)",
                self.display_fps(),
                self.shown,
                self.measured_s,
                self.pace_fps
            );
            println!(
                "grid              {} ticks: {} repeats (the previous frame shown again), {} skipped (superseded before display), {} overruns (frame not ready for the next tick), {} late ticks",
                self.vsyncs,
                self.repeats(),
                self.dropped,
                self.missed,
                self.late_ticks
            );
        } else if self.args.mode == Mode::Offscreen {
            println!(
                "offscreen_fps     {:.1}   ({} frames drawn and rendered, back to back, no pacing)",
                self.display_fps(),
                self.shown
            );
        } else if self.args.mode.needs_window() {
            println!(
                "display_fps       {:.1}   ({} frames shown, {} dropped, {} reached the UI)",
                self.display_fps(),
                self.shown,
                self.dropped,
                self.received
            );
            println!(
                "vsync_fps         {:.1}   (paint callbacks per second)",
                self.vsync_fps()
            );
        }
        if self.args.mode == Mode::Realtime || self.pace_fps > 0.0 {
            println!(
                "drop_rate         {:.2}%   ({} frames dropped inside the measured window of {} shown + dropped due; `dropped` above counts the whole process)",
                self.drop_rate_pct(),
                self.dropped_window,
                self.shown
            );
        }
        if self.args.mode.needs_window()
            && let Some(ms) = self.first_frame_ms
        {
            println!("first_frame_ms    {ms:.0}   (process start to first painted frame)");
        }
        println!(
            "decoded_fps       {:.1}   ({} frames decoded in {:.2} s{})",
            self.decoded_fps(),
            self.decode.frames,
            self.decode.wall.as_secs_f64(),
            if self.args.mode == Mode::Decode {
                String::new()
            } else {
                format!(
                    "; {:.1} fps if it had never waited on the UI (an estimate: still includes up to 1 ms of poll sleep per wait and the reopen at each loop of the clip)",
                    self.decode.unblocked_fps()
                )
            },
        );
        println!(
            "cpu_pct           process {:.1} (= {:.1} % of {} cpus) over the measured window",
            self.cpu_process_pct, self.cpu_machine_pct, self.logical_cpus,
        );
        // Not a decomposition of the line above, so it is reported apart.
        // Without a per-thread CPU clock this would print a zero that reads
        // as "the decoder thread did no work".
        let (scope, _) = self.decoder_thread_scope();
        match self.cpu_decoder_pct {
            Some(pct) => println!(
                "decoder_thread_pct {pct:.1}   (the thread that calls libavcodec, {scope}; the frame-thread workers are inside the process figure)"
            ),
            None => println!(
                "decoder_thread_pct n/a     (this platform gives the spike no per-thread CPU clock)"
            ),
        }
        if self.args.mode.needs_window() {
            println!(
                "cpu_ms_per_frame  {:.2}   (process CPU per frame shown)",
                self.cpu_ms_per_frame()
            );
        }
        // Live and emulated playback: whether the picture keeps up with the
        // timeline, which the grid counters above do not tell.
        if self.args.mode == Mode::Realtime || self.pace_fps > 0.0 {
            let due = self.samples.lateness.summary();
            println!(
                "lateness_ms       mean {:.1}, p50 {:.1}, p95 {:.1}, max {:.1}   (timeline clock minus the pts of each new frame when it was painted)",
                due.mean, due.p50, due.p95, due.max
            );
        }
        println!("{:-<80}", "");
        println!("stage ms          frames     mean      p50      p95      p99      max");
        if self.decode.frames > 0 {
            println!(
                "{:<18}{:>7}{:>9.2}   (libavcodec send_packet + receive_frame, amortised)",
                "decode",
                self.decode.frames,
                self.decode_ms_per_frame()
            );
        }
        line("sws_scale", self.sws().summary());
        line("readback", self.readback().summary());
        line("pack", self.pack().summary());
        line("alloc (upload)", self.samples.alloc.summary());
        line("paint_image", self.samples.paint.summary());
        line("gpui frame", self.samples.frame.summary());
        line("render_to_image", self.samples.render.summary());
        line("frame interval", self.samples.interval.summary());
        line("pipeline", self.samples.pipeline.summary());
        if self.args.mode.needs_window() && self.decode.frames > 0 {
            println!(
                "{:<18}{:>7}{:>9.1}   (decoder thread waiting on a full UI queue)",
                "blocked_pct",
                "",
                self.blocked_pct()
            );
        }
        if self.decode.errors > 0 {
            println!("decoder errors: {}", self.decode.errors);
        }
        if self.env.timed_out {
            println!("WATCHDOG: the run was ended by its deadline, not by its measured window.");
        }
    }

    fn print_seek(&self, seek: &SeekTotals) {
        println!("{:-<80}", "");
        println!(
            "seek targets      {} spread over the clip and shuffled; {} failed, {} uncovered (first frame already past the target)",
            seek.targets, seek.failures, seek.uncovered
        );
        let reach = seek.reach.summary();
        println!(
            "seek_reach_ms     mean {:.2}, p50 {:.2}, p95 {:.2}, p99 {:.2}, max {:.2}   (seek call + flush + decode until the first frame at or after the target)",
            reach.mean, reach.p50, reach.p95, reach.p99, reach.max
        );
        let call = seek.seek_call.summary();
        println!(
            "seek_call_ms      mean {:.2}, p50 {:.2}, p95 {:.2}, p99 {:.2}, max {:.2}   (demux seek + decoder flush only)",
            call.mean, call.p50, call.p95, call.p99, call.max
        );
        if reach.n > 0 {
            println!(
                "frames per seek   {:.1}   (from the landing keyframe to the target frame, mean)",
                seek.frames_decoded as f64 / reach.n as f64
            );
        }
        println!(
            "cpu_pct           process {:.1} over the timed seeks ({:.2} s), one core = 100%",
            pct(seek.process_cpu, seek.wall),
            seek.wall.as_secs_f64()
        );
        println!(
            "background_decoders {}   (pipeline decoder threads alive during the seeks; must be 0)",
            seek.background_decoders
        );
    }

    fn print_multi(&self, multi: &MultiTotals) {
        println!("{:-<80}", "");
        let window = multi.window_s.max(1e-9);
        println!(
            "multi_fps         {:.1}   ({} frames across {} streams in {:.2} s)",
            multi.frames as f64 / window,
            multi.frames,
            multi.streams,
            multi.window_s
        );
        let per: Vec<String> = multi
            .per_stream_frames
            .iter()
            .map(|frames| format!("{:.1}", *frames as f64 / window))
            .collect();
        println!("per-stream fps    {}", per.join(" / "));
        println!(
            "streams ok        {}/{}   ({} clip passes started)",
            multi.streams_ok, multi.streams, multi.passes
        );
        for error in &multi.per_stream_errors {
            println!("stream error:     {error}");
        }
        println!(
            "cpu_pct           process {:.1}, decoder threads (sum) {:.1} over the measured window, one core = 100%",
            pct(multi.process_cpu, multi.window_wall),
            pct(multi.thread_cpu, multi.window_wall)
        );
        if multi.frames > 0 {
            println!(
                "decode_ms/frame   {:.2}   (send_packet + receive_frame, all streams, mean)",
                multi.decode_s * 1000.0 / multi.frames as f64
            );
        }
        println!(
            "background_decoders {}   (pipeline decoder threads alive during the window; must be 0 — exactly the {} streams above decode)",
            multi.background_decoders, multi.streams
        );
    }

    /// One pipe-separated line for the run scripts' tables.
    ///
    /// The first twelve columns are the Phase 0 format; the last four were
    /// appended for the hardware-decode spike: `hwaccel`, `hw_engaged`,
    /// `readback` (p50 ms) and `peak_rss_mib` (whole-life peak).
    pub fn to_row(&self) -> String {
        let p50 = |s: Summary| -> String {
            if s.n == 0 {
                "-".to_string()
            } else {
                format!("{:.2}", s.p50)
            }
        };
        let pace = if self.pace_fps > 0.0 {
            format!("{}Hz", self.pace_fps as u32)
        } else {
            "-".to_string()
        };
        let hw_engaged = if !self.hw_requested() {
            "-".to_string()
        } else if self.hw_engaged() {
            "yes".to_string()
        } else {
            "no".to_string()
        };
        match &self.extra {
            Extra::Seek(seek) => format!(
                "RESULT_ROW {}|{}|{}|-|{:.0}|-|-|-|-|-|-|-|{}|{}|-|{:.1}",
                self.args.label,
                self.args.mode.name(),
                pace,
                pct(seek.process_cpu, seek.wall),
                self.args.hwaccel.name(),
                hw_engaged,
                self.peak_rss_mib,
            ),
            Extra::Multi(multi) => {
                let window = multi.window_s.max(1e-9);
                let cpu_ms_per_frame = if multi.frames > 0 {
                    multi.process_cpu.as_secs_f64() * 1000.0 / multi.frames as f64
                } else {
                    0.0
                };
                format!(
                    "RESULT_ROW {}|{}|{}|{:.1}|{:.0}|{:.1}|{:.1}|-|-|-|-|-|{}|{}|-|{:.1}",
                    self.args.label,
                    self.args.mode.name(),
                    pace,
                    multi.frames as f64 / window,
                    pct(multi.process_cpu, multi.window_wall),
                    pct(multi.thread_cpu, multi.window_wall),
                    cpu_ms_per_frame,
                    self.args.hwaccel.name(),
                    hw_engaged,
                    self.peak_rss_mib,
                )
            }
            Extra::None => {
                let fps = if self.args.mode == Mode::Decode {
                    self.decoded_fps()
                } else {
                    self.display_fps()
                };
                format!(
                    "RESULT_ROW {}|{}|{}|{:.1}|{:.0}|{}|{:.1}|{}|{}|{}|{}|{}|{}|{}|{}|{:.1}",
                    self.args.label,
                    self.args.mode.name(),
                    pace,
                    fps,
                    self.cpu_process_pct,
                    self.cpu_decoder_pct
                        .map_or("n/a".to_string(), |pct| format!("{pct:.1}")),
                    self.cpu_ms_per_frame(),
                    p50(self.sws().summary()),
                    p50(self.pack().summary()),
                    p50(self.samples.paint.summary()),
                    p50(self.samples.frame.summary()),
                    p50(self.samples.render.summary()),
                    self.args.hwaccel.name(),
                    hw_engaged,
                    p50(self.readback().summary()),
                    self.peak_rss_mib,
                )
            }
        }
    }

    /// One compact JSON object on a single line, prefixed so scripts can grep it.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let input = self
            .args
            .input
            .as_ref()
            .map_or_else(String::new, |path| path.display().to_string());
        let _ = write!(
            out,
            "{{\"label\":{},\"mode\":\"{}\",\"input\":{}",
            json_string(&self.args.label),
            self.args.mode.name(),
            json_string(&input)
        );
        match &self.probe {
            Some(probe) => {
                let _ = write!(
                    out,
                    ",\"codec\":{},\"profile\":{},\"width\":{},\"height\":{},\"pix_fmt\":{},\"fps\":{:.3},\"duration_s\":{:.3},\"frames\":{},\"bit_rate_kbps\":{}",
                    json_string(&probe.codec),
                    json_string(&probe.profile),
                    probe.width,
                    probe.height,
                    json_string(&probe.pix_fmt),
                    probe.fps,
                    probe.duration_s,
                    probe.frames,
                    probe.bit_rate_kbps
                );
            }
            None => out.push_str(",\"codec\":null,\"width\":null,\"height\":null"),
        }
        let _ = write!(
            out,
            ",\"measured_s\":{:.3},\"shown\":{},\"dropped\":{},\"dropped_window\":{},\"drop_rate_pct\":{:.3},\"received\":{},\"display_fps\":{:.3},\"vsync_fps\":{:.3},\"decoded_fps\":{:.3},\"decode_unblocked_fps\":{:.3}",
            self.measured_s,
            self.shown,
            self.dropped,
            self.dropped_window,
            self.drop_rate_pct(),
            self.received,
            self.display_fps(),
            self.vsync_fps(),
            self.decoded_fps(),
            self.decode.unblocked_fps()
        );
        let _ = write!(
            out,
            ",\"cpu_process_pct\":{:.2},\"cpu_machine_pct\":{:.2},\"cpu_decoder_thread_pct\":{},\"cpu_decoder_thread_scope\":\"{}\",\"logical_cpus\":{}",
            self.cpu_process_pct,
            self.cpu_machine_pct,
            self.cpu_decoder_pct
                .map_or("null".to_string(), |pct| format!("{pct:.2}")),
            self.cpu_decoder_pct
                .map_or("n/a", |_| self.decoder_thread_scope().1),
            self.logical_cpus
        );
        let _ = write!(
            out,
            ",\"pace_hz\":{:.3},\"ticks\":{},\"repeats\":{},\"skipped\":{},\"overruns\":{},\"late_ticks\":{},\"cpu_ms_per_frame\":{:.3},\"scale_factor\":{:.2},\"refresh_hz\":{},\"canvas_px\":[{},{}],\"window_active_ratio\":{},\"first_frame_ms\":{},\"timed_out\":{},\"never_painted\":{}",
            self.pace_fps,
            self.vsyncs,
            self.repeats(),
            self.dropped,
            self.missed,
            self.late_ticks,
            self.cpu_ms_per_frame(),
            self.env.scale_factor,
            opt_f64(self.env.refresh_hz),
            self.env.canvas_px.0,
            self.env.canvas_px.1,
            opt_f64(self.env.window_active_ratio),
            opt_f64(self.first_frame_ms),
            self.env.timed_out,
            self.never_painted
        );
        let _ = write!(
            out,
            ",\"decode_ms_per_frame\":{:.3},\"threads\":{},\"decode_wall_s\":{:.3},\"decode_blocked_pct\":{:.2},\"decode_errors\":{}",
            self.decode_ms_per_frame(),
            self.decode.threads,
            self.decode.wall.as_secs_f64(),
            self.blocked_pct(),
            self.decode.errors
        );
        let _ = write!(
            out,
            ",\"hwaccel\":\"{}\",\"hw_engaged\":{},\"hw_frames\":{},\"sw_frames\":{},\"hw_engaged_at_open\":{},\"hw_error\":{},\"peak_rss_mib\":{:.1}",
            self.args.hwaccel.name(),
            self.hw_engaged(),
            self.hw_frames(),
            self.sw_frames(),
            self.hw_engaged_at_open(),
            match self.hw_error() {
                Some(reason) => json_string(reason),
                None => "null".to_string(),
            },
            self.peak_rss_mib
        );
        let _ = write!(
            out,
            ",\"hw_verdict\":\"{}\",\"hw_failed\":{}",
            self.hw_verdict().name(),
            self.hw_failed()
        );
        let _ = write!(
            out,
            ",\"xpc_service_cpu_pct\":{}",
            match self.xpc_cpu_pct() {
                Some(value) => format!("{value:.2}"),
                None => "null".to_string(),
            }
        );
        let mut summary = |name: &str, s: Summary| {
            let _ = write!(
                out,
                ",\"{name}\":{{\"n\":{},\"mean\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}}",
                s.n, s.mean, s.p50, s.p95, s.p99, s.max
            );
        };
        summary("sws_ms", self.sws().summary());
        summary("readback_ms", self.readback().summary());
        summary("pack_ms", self.pack().summary());
        summary("alloc_ms", self.samples.alloc.summary());
        summary("paint_ms", self.samples.paint.summary());
        summary("frame_ms", self.samples.frame.summary());
        summary("render_ms", self.samples.render.summary());
        summary("interval_ms", self.samples.interval.summary());
        summary("pipeline_ms", self.samples.pipeline.summary());
        summary("lateness_ms", self.samples.lateness.summary());
        let summary_json = |s: Summary| -> String {
            format!(
                "{{\"n\":{},\"mean\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}}",
                s.n, s.mean, s.p50, s.p95, s.p99, s.max
            )
        };
        match &self.extra {
            Extra::Seek(seek) => {
                let frames_per_seek = if seek.reach.summary().n > 0 {
                    seek.frames_decoded as f64 / seek.reach.summary().n as f64
                } else {
                    0.0
                };
                let _ = write!(
                    out,
                    ",\"seek\":{{\"targets\":{},\"failures\":{},\"uncovered\":{},\"frames_decoded\":{},\"frames_per_seek_mean\":{:.2},\"seek_call_ms\":{},\"reach_ms\":{},\"cpu_pct\":{:.2},\"wall_s\":{:.3},\"background_decoders\":{}}}",
                    seek.targets,
                    seek.failures,
                    seek.uncovered,
                    seek.frames_decoded,
                    frames_per_seek,
                    summary_json(seek.seek_call.summary()),
                    summary_json(seek.reach.summary()),
                    pct(seek.process_cpu, seek.wall),
                    seek.wall.as_secs_f64(),
                    seek.background_decoders
                );
            }
            Extra::Multi(multi) => {
                let window = multi.window_s.max(1e-9);
                let per_stream: Vec<String> =
                    multi.per_stream_frames.iter().map(u64::to_string).collect();
                let errors: Vec<String> = multi
                    .per_stream_errors
                    .iter()
                    .map(|error| json_string(error))
                    .collect();
                let decode_ms = if multi.frames > 0 {
                    multi.decode_s * 1000.0 / multi.frames as f64
                } else {
                    0.0
                };
                let _ = write!(
                    out,
                    ",\"multi\":{{\"streams\":{},\"streams_ok\":{},\"window_s\":{:.3},\"frames\":{},\"fps\":{:.3},\"per_stream_frames\":[{}],\"per_stream_errors\":[{}],\"passes\":{},\"decode_ms_per_frame\":{:.3},\"process_cpu_pct\":{:.2},\"thread_cpu_pct_sum\":{:.2},\"background_decoders\":{},\"hw_engaged_at_open\":{}}}",
                    multi.streams,
                    multi.streams_ok,
                    multi.window_s,
                    multi.frames,
                    multi.frames as f64 / window,
                    per_stream.join(","),
                    errors.join(","),
                    multi.passes,
                    decode_ms,
                    pct(multi.process_cpu, multi.window_wall),
                    pct(multi.thread_cpu, multi.window_wall),
                    multi.background_decoders,
                    multi.hw_engaged_at_open
                );
            }
            Extra::None => {}
        }
        out.push('}');
        out
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// CPU % over a window: (cpu time delta) / (wall time delta) * 100.
fn pct(cpu: Duration, wall: Duration) -> f64 {
    if wall.as_secs_f64() > 0.0 {
        cpu.as_secs_f64() / wall.as_secs_f64() * 100.0
    } else {
        0.0
    }
}

fn opt_f64(value: Option<f64>) -> String {
    value.map_or("null".to_string(), |value| format!("{value:.3}"))
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod hw_verdict_tests {
    use super::*;

    #[test]
    fn verdict_separates_fallback_from_no_frames() {
        // Software requested: nothing to check.
        assert_eq!(hw_verdict(false, false, 0, 100), HwVerdict::Engaged);
        // VideoToolbox engaged: hardware frames came back.
        assert_eq!(hw_verdict(true, false, 100, 0), HwVerdict::Engaged);
        // Silent software fallback: frames decoded, none hardware.
        assert_eq!(hw_verdict(true, false, 0, 100), HwVerdict::Fallback);
        // Device context could not be created/attached.
        assert_eq!(hw_verdict(true, true, 0, 0), HwVerdict::SetupFailed);
        // Nothing decoded at all: a failed seek/multi run is not a hardware
        // fallback and must not become exit 3.
        assert_eq!(hw_verdict(true, false, 0, 0), HwVerdict::NoFrames);
    }

    #[test]
    fn only_fallback_and_setup_failure_are_hardware_failures() {
        assert!(hw_failed_verdict(HwVerdict::Fallback));
        assert!(hw_failed_verdict(HwVerdict::SetupFailed));
        assert!(!hw_failed_verdict(HwVerdict::Engaged));
        assert!(!hw_failed_verdict(HwVerdict::NoFrames));
    }
}

//! Sample collection and the result row / JSON of the timeline-canvas spike.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::args::{Args, Mode};
use crate::model::{AUDIO_TRACKS, Timeline, VIDEO_TRACKS};
use crate::sysinfo;
use crate::view::{Outcome, millis};

/// One measurement series (milliseconds).
#[derive(Clone, Debug, Default)]
pub struct Collector {
    values: Vec<f64>,
}

impl Collector {
    pub fn push(&mut self, value: f64) {
        self.values.push(value);
    }

    pub fn stats(&self) -> Stats {
        Stats::of(&self.values)
    }
}

/// Percentiles of one series in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub n: u64,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

impl Stats {
    pub fn of(values: &[f64]) -> Self {
        if values.is_empty() {
            return Self::default();
        }
        let mut sorted = values.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let last = sorted.len() - 1;
        let at = |q: f64| sorted[((last as f64) * q).round() as usize].min(sorted[last]);
        Self {
            n: values.len() as u64,
            mean: values.iter().sum::<f64>() / values.len() as f64,
            p50: at(0.50),
            p95: at(0.95),
            p99: at(0.99),
            max: sorted[last],
        }
    }
}

/// Per-frame samples of the measured window.
#[derive(Clone, Debug, Default)]
pub struct Samples {
    /// One canvas frame: render start to the end of the paint callback.
    pub frame: Collector,
    /// `Window::render_to_image`: GPU render plus pixel read-back
    /// (`offscreen` unpaced only; the paced emulation skips it like playback).
    pub render: Collector,
    /// `frame + render` (the full cost of the offscreen measurement loop).
    pub total: Collector,
    /// Between consecutive frame starts.
    pub interval: Collector,
}

/// The frame-time acceptance threshold from `docs/ARCHITECTURE.md` §6:
/// dragging the playhead with 500 clips >= 50 fps, i.e. p95 <= 20 ms.
pub const BUDGET_MS: f64 = 20.0;
/// The frame rate the budget stands for.
pub const MIN_FPS: f64 = 50.0;

/// Everything one run measured.
pub struct Report {
    args: Args,
    timeline: Arc<Timeline>,
    env: crate::view::Environment,
    measured_s: f64,
    frames: u64,
    missed: u64,
    late_ticks: u64,
    samples: Samples,
    cpu_process_pct: f64,
    cpu_window: Option<(Duration, Duration)>,
    first_frame_ms: Option<f64>,
    peak_rss_mib: f64,
    never_painted: bool,
    paints: u64,
    drawn_clips: u32,
    drawn_quads: u32,
    drawn_labels: u32,
}

impl Report {
    pub fn new(args: Args, timeline: Arc<Timeline>, outcome: Outcome, started: Instant) -> Self {
        let (cpu, wall) = outcome
            .cpu_window
            .unwrap_or((Duration::ZERO, Duration::ZERO));
        let cpu_process_pct = if wall.as_secs_f64() > 0.0 {
            cpu.as_secs_f64() / wall.as_secs_f64() * 100.0
        } else {
            0.0
        };
        Self {
            args,
            timeline,
            env: outcome.env,
            measured_s: outcome.measured_s,
            frames: outcome.frames,
            missed: outcome.missed,
            late_ticks: outcome.late_ticks,
            samples: outcome.samples,
            cpu_process_pct,
            cpu_window: Some((cpu, wall)),
            first_frame_ms: outcome.first_paint.map(|at| millis(at - started)),
            peak_rss_mib: sysinfo::peak_rss_mib(),
            never_painted: outcome.first_paint.is_none(),
            paints: outcome.paints,
            drawn_clips: outcome.drawn_clips,
            drawn_quads: outcome.drawn_quads,
            drawn_labels: outcome.drawn_labels,
        }
    }

    fn fps(&self) -> f64 {
        if self.measured_s > 0.0 {
            self.frames as f64 / self.measured_s
        } else {
            0.0
        }
    }

    fn cpu_ms_per_frame(&self) -> f64 {
        if self.frames > 0 {
            self.cpu_process_pct * 10.0 * self.measured_s / self.frames as f64
        } else {
            0.0
        }
    }

    pub fn never_painted(&self) -> bool {
        self.never_painted
    }

    pub fn timed_out(&self) -> bool {
        self.env.timed_out
    }

    /// The acceptance question (docs/ARCHITECTURE.md §6): dragging the
    /// playhead with 500 clips >= 50 fps, i.e. frame-time p95 <= 20 ms.
    fn budget_ok(&self) -> bool {
        let stats = self.samples.frame.stats();
        stats.n > 0 && stats.p95 <= BUDGET_MS && self.fps() >= MIN_FPS
    }

    pub fn print(&self) {
        println!(
            "== spike-c-timeline · {} · {} ==",
            self.args.mode.name(),
            self.args.label
        );
        for fact in sysinfo::machine_lines() {
            println!("machine: {fact}");
        }
        println!(
            "timeline: {} tracks ({} video + {} audio), {} clips, {:.1} s; {} markers, {} captions",
            VIDEO_TRACKS + AUDIO_TRACKS,
            VIDEO_TRACKS,
            AUDIO_TRACKS,
            self.timeline.clips.len(),
            self.timeline.duration,
            self.timeline.markers.len(),
            self.timeline.captions.len(),
        );
        let view_detail = match self.args.view {
            crate::args::ViewMode::Full => "whole timeline in view".to_string(),
            crate::args::ViewMode::Normal => {
                format!(
                    "{:.1} s visible following the playhead",
                    self.args.visible_seconds
                )
            }
        };
        let canvas = format!("{}x{}", self.env.canvas_px.0, self.env.canvas_px.1);
        let refresh = self
            .env
            .refresh_hz
            .map_or("?".to_string(), |hz| format!("{hz:.1}"));
        let active = self
            .env
            .window_active_ratio
            .map_or("n/a".to_string(), |ratio| format!("{:.0}%", ratio * 100.0));
        println!(
            "view:    {} ({}) · canvas {} px · scale {}x · refresh {} Hz · window active {}",
            self.args.view.name(),
            view_detail,
            canvas,
            self.env.scale_factor,
            refresh,
            active,
        );
        println!(
            "run:     warm-up {:.1} s, measured {:.2} s, {}{}",
            self.args.warmup,
            self.measured_s,
            if self.args.pace_fps > 0.0 {
                format!("{:.0} Hz emulated refresh grid", self.args.pace_fps)
            } else if self.args.mode == Mode::Offscreen {
                "unpaced (render_to_image every frame)".to_string()
            } else {
                "display refresh driven".to_string()
            },
            if self.args.pace_fps > 0.0 {
                format!(
                    "; {} overruns (a tick due while the previous frame was not done), {} late ticks",
                    self.missed, self.late_ticks
                )
            } else {
                String::new()
            },
        );
        if self.never_painted {
            println!(
                "NO FRAMES PAINTED: the window never painted one. GPUI pauses a window's display link while it is occluded (session locked, display asleep, window covered)."
            );
        }
        if let (true, Some((cpu, wall))) = (self.args.mode == Mode::Offscreen, self.cpu_window) {
            println!(
                "cpu window {:.2} s of CPU over {:.2} s wall (first to last counted frame)",
                cpu.as_secs_f64(),
                wall.as_secs_f64()
            );
        }
        println!(
            "display_fps       {:.1}   ({} frames in {:.2} s)",
            self.fps(),
            self.frames,
            self.measured_s
        );
        if let Some(ms) = self.first_frame_ms {
            println!("first_frame_ms    {ms:.0}   (process start to first painted frame)");
        }
        println!(
            "painted:          {} paint callbacks; last frame drew {} clips, {} quads, {} text labels",
            self.paints, self.drawn_clips, self.drawn_quads, self.drawn_labels
        );
        println!(
            "cpu_pct           process {:.1} over the measured window, one core = 100%",
            self.cpu_process_pct
        );
        println!(
            "cpu_ms_per_frame  {:.2}   (process CPU per frame counted)",
            self.cpu_ms_per_frame()
        );
        println!(
            "rss:              peak {:.0} MiB (whole process lifetime, getrusage)",
            self.peak_rss_mib
        );
        println!("{:-<80}", "");
        let line = |name: &str, s: Stats| {
            println!(
                "{name:<18}{:>7}{:>9.2}{:>9.2}{:>9.2}{:>9.2}{:>9.2}",
                s.n, s.mean, s.p50, s.p95, s.p99, s.max
            );
        };
        println!("stage ms          frames     mean      p50      p95      p99      max");
        line("frame (canvas)", self.samples.frame.stats());
        line("render_to_image", self.samples.render.stats());
        line("frame+render", self.samples.total.stats());
        line("interval", self.samples.interval.stats());
        let frame = self.samples.frame.stats();
        println!(
            "budget:           frame p95 {:.2} ms <= {:.0} ms and {:.1} fps >= {:.0}: {}",
            frame.p95,
            BUDGET_MS,
            self.fps(),
            MIN_FPS,
            if self.budget_ok() { "PASS" } else { "FAIL" }
        );
        if self.env.timed_out {
            println!("WATCHDOG: the run was ended by its deadline, not by its measured window.");
        }
    }

    /// One pipe-separated row for `run_all.sh`'s table.
    pub fn to_row(&self) -> String {
        let frame = self.samples.frame.stats();
        let render = self.samples.render.stats();
        format!(
            "RESULT_ROW {}|{}|{}|{}|{}|{:.1}|{:.2}|{:.2}|{:.2}|{:.2}|{}|{:.0}|{:.1}|{:.1}",
            self.args.label,
            self.args.mode.name(),
            self.timeline.clips.len(),
            self.args.view.name(),
            if self.args.pace_fps > 0.0 {
                format!("{}Hz", self.args.pace_fps as u32)
            } else {
                "-".to_string()
            },
            self.fps(),
            frame.p50,
            frame.p95,
            frame.p99,
            frame.max,
            if render.n > 0 {
                format!("{:.2}", render.p95)
            } else {
                "-".to_string()
            },
            self.cpu_process_pct,
            self.cpu_ms_per_frame(),
            self.peak_rss_mib,
        )
    }

    /// One compact JSON object on a single line, prefixed for scripts.
    pub fn to_json(&self) -> String {
        let frame = self.samples.frame.stats();
        let render = self.samples.render.stats();
        let total = self.samples.total.stats();
        let interval = self.samples.interval.stats();
        let stats = |s: Stats| {
            format!(
                "{{\"n\":{},\"mean\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}}",
                s.n, s.mean, s.p50, s.p95, s.p99, s.max
            )
        };
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"label\":{},\"mode\":\"{}\",\"clips\":{},\"view\":\"{}\",\"visible_seconds\":{:.2},\"pace_hz\":{:.3},\"measured_s\":{:.3},\"frames\":{},\"display_fps\":{:.3},\"overruns\":{},\"late_ticks\":{},\"cpu_process_pct\":{:.2},\"cpu_ms_per_frame\":{:.3},\"peak_rss_mib\":{:.1},\"budget_ms\":{:.1},\"budget_ok\":{},\"frame_ms\":{},\"render_ms\":{},\"total_ms\":{},\"interval_ms\":{},\"scale_factor\":{:.2},\"refresh_hz\":{},\"canvas_px\":[{},{}],\"window_active_ratio\":{},\"first_frame_ms\":{},\"timed_out\":{},\"never_painted\":{},\"paint_callbacks\":{},\"last_frame_clips\":{},\"last_frame_quads\":{},\"last_frame_labels\":{}",
            json_string(&self.args.label),
            self.args.mode.name(),
            self.timeline.clips.len(),
            self.args.view.name(),
            self.args.visible_seconds,
            self.args.pace_fps,
            self.measured_s,
            self.frames,
            self.fps(),
            self.missed,
            self.late_ticks,
            self.cpu_process_pct,
            self.cpu_ms_per_frame(),
            self.peak_rss_mib,
            BUDGET_MS,
            self.budget_ok(),
            stats(frame),
            stats(render),
            stats(total),
            stats(interval),
            self.env.scale_factor,
            opt_f64(self.env.refresh_hz),
            self.env.canvas_px.0,
            self.env.canvas_px.1,
            opt_f64(self.env.window_active_ratio),
            opt_f64(self.first_frame_ms),
            self.env.timed_out,
            self.never_painted,
            self.paints,
            self.drawn_clips,
            self.drawn_quads,
            self.drawn_labels,
        );
        out.push('}');
        out
    }
}

fn opt_f64(value: Option<f64>) -> String {
    value.map_or("null".to_string(), |v| format!("{v:.3}"))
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
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_nearest_rank() {
        let stats = Stats::of(&[5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!(stats.n, 5);
        assert_eq!(stats.p50, 3.0);
        assert_eq!(stats.p95, 5.0);
        assert_eq!(stats.max, 5.0);
    }

    #[test]
    fn empty_series_is_zero() {
        let stats = Stats::of(&[]);
        assert_eq!(stats.n, 0);
        assert_eq!(stats.p95, 0.0);
    }
}

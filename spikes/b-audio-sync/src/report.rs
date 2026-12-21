//! The result row: one human-readable block and one `RESULT_JSON` line.

use std::fmt::Write as _;

use crate::args::Args;
use crate::audio::{Clock, DeviceInfo};
use crate::lead::LeadSource;
use crate::machine;
use crate::stats::Summary;
use crate::view::Outcome;

/// The measured sync error of every frame, in milliseconds.
pub struct Report {
    args: Args,
    outcome: Outcome,
    device: DeviceInfo,
    source_seconds: f64,
    decode_offset_ms: Option<f64>,
    callbacks: u64,
    callback_jitter: Summary,
    /// Frames per audio callback as the stream really ran.
    callback_frames: u32,
    /// Playhead time minus the audio heard when the frame was ready.
    errors: Vec<f64>,
    refresh_ms: Option<f64>,
}

impl Report {
    pub fn new(
        args: Args,
        outcome: Outcome,
        device: DeviceInfo,
        source_seconds: f64,
        decode_offset_ms: Option<f64>,
        clock: &Clock,
    ) -> Self {
        let errors: Vec<f64> = outcome
            .frames
            .iter()
            .map(|frame| (frame.t_vis - frame.t_heard) * 1000.0)
            .collect();
        // The measured frame interval (p50, whole run including warm-up):
        // any interval sample is enough, so a short live window still
        // reports its measured refresh instead of null.
        let intervals = outcome.interval_ms.summary();
        let refresh_ms = (intervals.n > 0).then_some(intervals.p50);
        let callbacks = clock.callbacks();
        let callback_frames = clock.callback_frames();
        let callback_jitter = Summary::of(&clock.callback_jitter());
        Self {
            args,
            outcome,
            device,
            source_seconds,
            decode_offset_ms,
            callbacks,
            callback_jitter,
            callback_frames,
            errors,
            refresh_ms,
        }
    }

    /// Mean error of the first and of the last tenth of the window.
    fn drift_ms(&self) -> Option<f64> {
        let n = self.errors.len();
        if n < 20 {
            return None;
        }
        let edge = n / 10;
        let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len() as f64;
        Some(mean(&self.errors[n - edge..]) - mean(&self.errors[..edge]))
    }

    pub fn print(&self) {
        let frame_errors = signed(&self.errors);
        let magnitude = Summary::of(&self.errors.iter().map(|e| e.abs()).collect::<Vec<_>>());
        let line = |name: &str, s: Summary| {
            println!(
                "{name:<20}{:>7}{:>9.2}{:>9.2}{:>9.2}{:>9.2}{:>9.2}",
                s.n, s.mean, s.p50, s.p95, s.p99, s.max
            );
        };
        println!(
            "== spike-b-audio · {} · {} ==",
            self.args.mode.name(),
            self.args.label
        );
        for fact in machine::machine_lines() {
            println!("machine: {fact}");
        }
        println!(
            "audio:   {} · {} Hz · {} ch · {:.2} s (decoded with FFmpeg)",
            self.args.input.display(),
            self.device.rate,
            self.device.channels,
            self.source_seconds
        );
        if let Some(offset) = self.decode_offset_ms {
            println!(
                "decode_offset_ms     {offset:+.2}   (first sample of the decode against {})",
                self.args
                    .reference
                    .as_ref()
                    .map_or(String::new(), |path| path.display().to_string())
            );
        }
        println!(
            "device:  {} · {} Hz · {} ch · {:?} · {} frames per callback (asked {}) · device I/O buffer {} frames",
            self.device.name,
            self.device.rate,
            self.device.channels,
            self.device.sample_format,
            self.callback_frames,
            self.device
                .requested_buffer_frames
                .map_or("default".to_string(), |frames| frames.to_string()),
            self.device
                .latency
                .map_or(0, |latency| latency.buffer_frames),
        );
        println!(
            "latency_ms           {:.2}   ({})",
            self.device
                .latency
                .map_or(0.0, |latency| f64::from(latency.total_frames()) * 1000.0
                    / f64::from(self.device.rate)),
            self.device
                .latency
                .map_or("unknown".to_string(), |latency| {
                    format!(
                        "buffer {} + device {} + safety {} frames",
                        latency.buffer_frames, latency.device_frames, latency.safety_frames
                    )
                })
        );
        println!(
            "run:     frame period {} ms · warm-up {:.1} s · measured {:.2} s · {} frames · {} audio callbacks",
            self.refresh_ms
                .map_or(format!("{:.4}", self.args.interval_ms), |ms| format!(
                    "{ms:.2}"
                )),
            self.args.warmup,
            self.outcome.measured_s,
            self.outcome.frames.len(),
            self.callbacks
        );
        if self.args.mode == crate::args::Mode::Live {
            println!(
                "live:    lead {:.3} ms ({}) · measured refresh {}",
                self.outcome.live_lead_ms.unwrap_or(0.0),
                lead_source_name(self.outcome.live_lead_source),
                self.live_refresh_ms()
                    .map_or("n/a".to_string(), |ms| format!(
                        "{ms:.2} ms ({:.1} Hz)",
                        1000.0 / ms
                    )),
            );
        }
        if self.outcome.never_painted {
            println!(
                "NO FRAMES: the window never produced one. GPUI pauses a window's display link while it is occluded (session locked, display asleep, window covered); use --mode timer."
            );
        }
        println!("{:-<84}", "");
        println!(
            "sync_error_ms        mean {:+.2} · |e| p50 {:.2} · p95 {:.2} · p99 {:.2} · max {:.2}",
            frame_errors.mean, magnitude.p50, magnitude.p95, magnitude.p99, magnitude.max
        );
        match self.args.mode {
            crate::args::Mode::Timer => println!(
                "                     (playhead time minus audio heard the moment the frame is rendered; no display pacing)"
            ),
            crate::args::Mode::Live => println!(
                "                     (playhead time minus audio heard at paint: the lead drawn on purpose is {:.2} ms — {}; add the display pipeline's own delay)",
                self.outcome.live_lead_ms.unwrap_or(0.0),
                match self.outcome.live_lead_source {
                    Some(LeadSource::Flag) => "from --lead-ms",
                    Some(LeadSource::Measured) => "half the median measured frame interval",
                    Some(LeadSource::Fallback) => "fallback half of 120 Hz, too few frames",
                    None => "unknown",
                }
            ),
        }
        match self.drift_ms() {
            Some(drift) => println!(
                "drift_ms             {drift:+.3}   (mean error of the last tenth minus the first tenth of the window)"
            ),
            None => println!("drift_ms             n/a   (fewer than 20 frames)"),
        }
        println!("{:-<84}", "");
        println!("ms                  frames     mean      p50      p95      p99      max");
        line("draw", self.outcome.draw_ms.summary());
        line("render", self.outcome.render_ms.summary());
        line("frame interval", self.outcome.interval_ms.summary());
        line("callback jitter", self.callback_jitter);
        if self.outcome.timed_out {
            println!("WATCHDOG: the run was ended by its deadline, not by its measured window.");
        }
    }

    /// One compact JSON object on a single line, prefixed so scripts can grep it.
    pub fn to_json(&self) -> String {
        let signed = signed(&self.errors);
        let magnitude = Summary::of(&self.errors.iter().map(|e| e.abs()).collect::<Vec<_>>());
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"label\":{},\"mode\":\"{}\",\"measured_s\":{:.3},\"frames\":{},\"callbacks\":{},\"device\":{},\"sample_rate\":{},\"buffer_frames\":{},\"latency_frames\":{},\"latency_ms\":{:.3}",
            json_string(&self.args.label),
            self.args.mode.name(),
            self.outcome.measured_s,
            self.errors.len(),
            self.callbacks,
            json_string(&self.device.name),
            self.device.rate,
            self.callback_frames,
            self.device
                .latency
                .map_or(0, |latency| latency.total_frames()),
            self.device
                .latency
                .map_or(0.0, |latency| f64::from(latency.total_frames()) * 1000.0
                    / f64::from(self.device.rate)),
        );
        let _ = write!(
            out,
            ",\"decode_offset_ms\":{},\"sync_error_ms\":{{\"mean\":{:.3},\"abs_p50\":{:.3},\"abs_p95\":{:.3},\"abs_p99\":{:.3},\"abs_max\":{:.3}}},\"drift_ms\":{}",
            self.decode_offset_ms
                .map_or("null".to_string(), |v| format!("{v:.3}")),
            signed.mean,
            magnitude.p50,
            magnitude.p95,
            magnitude.p99,
            magnitude.max,
            self.drift_ms()
                .map_or("null".to_string(), |v| format!("{v:.4}")),
        );
        let mut summary = |name: &str, s: Summary| {
            let _ = write!(
                out,
                ",\"{name}\":{{\"n\":{},\"mean\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}}",
                s.n, s.mean, s.p50, s.p95, s.p99, s.max
            );
        };
        summary("draw_ms", self.outcome.draw_ms.summary());
        summary("render_ms", self.outcome.render_ms.summary());
        summary("interval_ms", self.outcome.interval_ms.summary());
        summary("callback_jitter_ms", self.callback_jitter);
        let _ = write!(
            out,
            ",\"live_lead_ms\":{},\"live_lead_source\":{},\"refresh_ms\":{},\"refresh_hz\":{},\"timed_out\":{},\"never_painted\":{}}}",
            self.outcome
                .live_lead_ms
                .map_or("null".to_string(), |v| format!("{v:.3}")),
            self.outcome
                .live_lead_source
                .map_or("null".to_string(), |source| {
                    format!("\"{}\"", source.name())
                }),
            self.live_refresh_ms()
                .map_or("null".to_string(), |ms| format!("{ms:.3}")),
            self.live_refresh_ms()
                .map_or("null".to_string(), |ms| format!("{:.2}", 1000.0 / ms)),
            self.outcome.timed_out,
            self.outcome.never_painted
        );
        out
    }

    /// One pipe-separated line for `run_all.sh`'s table.
    pub fn to_row(&self) -> String {
        let magnitude = Summary::of(&self.errors.iter().map(|e| e.abs()).collect::<Vec<_>>());
        let p50 = |s: Summary| -> String {
            if s.n == 0 {
                "-".to_string()
            } else {
                format!("{:.2}", s.p50)
            }
        };
        let opt = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{v:.2}"));
        format!(
            "RESULT_ROW {}|{}|{}|{:+.2}|{:.2}|{:.2}|{:.2}|{:.2}|{}|{:.2}|{}|{}|{}|{}|{}|{}",
            self.args.label,
            self.args.mode.name(),
            self.errors.len(),
            signed(&self.errors).mean,
            magnitude.p50,
            magnitude.p95,
            magnitude.p99,
            magnitude.max,
            opt(self.drift_ms()),
            self.device
                .latency
                .map_or(0.0, |latency| f64::from(latency.total_frames()) * 1000.0
                    / f64::from(self.device.rate)),
            self.callback_frames,
            p50(self.outcome.draw_ms.summary()),
            p50(self.outcome.render_ms.summary()),
            p50(self.outcome.interval_ms.summary()),
            opt(self.decode_offset_ms),
            opt(self.outcome.live_lead_ms),
        )
    }

    pub fn valid(&self) -> bool {
        !self.outcome.never_painted && !self.outcome.timed_out
    }

    /// The measured refresh interval (p50 frame interval, whole run including
    /// warm-up) in live mode: the display link's cadence, not a timer period.
    /// `None` in timer mode or when fewer than two frames gave no interval.
    fn live_refresh_ms(&self) -> Option<f64> {
        if self.args.mode == crate::args::Mode::Live {
            self.refresh_ms
        } else {
            None
        }
    }
}

/// `flag` / `measured` / `default` for the report line.
fn lead_source_name(source: Option<LeadSource>) -> &'static str {
    source.map_or("unknown", LeadSource::name)
}

/// Signed statistics of the error samples.
fn signed(values: &[f64]) -> Summary {
    Summary::of(values)
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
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
    use crate::args::Mode;
    use crate::audio::{DeviceInfo, Latency};
    use crate::lead::LeadSource;
    use crate::stats::{Samples, Summary};
    use crate::view::Frame;

    fn report_with(mode: Mode, interval_samples: &[f64]) -> Report {
        let mut interval_ms = Samples::default();
        for sample in interval_samples {
            interval_ms.push(*sample);
        }
        let live = mode == Mode::Live;
        Report {
            args: Args {
                input: "input.wav".into(),
                reference: None,
                mode,
                seconds: 60.0,
                warmup: 3.0,
                interval_ms: 1000.0 / 60.0,
                lead_ms: None,
                buffer_frames: 256,
                gain: 0.02,
                png: None,
                json: false,
                label: "beeps".into(),
            },
            outcome: Outcome {
                frames: vec![Frame {
                    t_vis: 1.001,
                    t_heard: 1.0,
                }],
                measured_s: 1.0,
                draw_ms: Samples::default(),
                render_ms: Samples::default(),
                interval_ms,
                live_lead_ms: live.then_some(8.3333),
                live_lead_source: live.then_some(LeadSource::Measured),
                never_painted: false,
                timed_out: false,
            },
            device: DeviceInfo {
                name: "test".into(),
                rate: 48_000,
                channels: 2,
                sample_format: cpal::SampleFormat::F32,
                requested_buffer_frames: Some(256),
                latency: Some(Latency {
                    buffer_frames: 256,
                    device_frames: 0,
                    safety_frames: 0,
                }),
            },
            source_seconds: 10.0,
            decode_offset_ms: None,
            callbacks: 100,
            callback_jitter: Summary::default(),
            callback_frames: 256,
            errors: vec![1.0],
            refresh_ms: (!interval_samples.is_empty()).then_some(1000.0 / 60.0),
        }
    }

    fn report(mode: Mode) -> Report {
        report_with(mode, &vec![1000.0 / 60.0; 25])
    }

    #[test]
    fn json_records_the_measured_refresh_and_lead() {
        let live = report(Mode::Live).to_json();
        for expected in [
            "\"live_lead_ms\":8.333",
            "\"live_lead_source\":\"measured\"",
            "\"refresh_ms\":16.667",
            "\"refresh_hz\":60.00",
        ] {
            assert!(live.contains(expected), "missing {expected} in {live}");
        }
        let timer = report(Mode::Timer).to_json();
        for expected in [
            "\"live_lead_ms\":null",
            "\"live_lead_source\":null",
            "\"refresh_ms\":null",
            "\"refresh_hz\":null",
        ] {
            assert!(timer.contains(expected), "missing {expected} in {timer}");
        }
    }

    #[test]
    fn short_live_window_still_reports_the_measured_refresh() {
        // One frame interval is enough: the old n > 20 threshold left these
        // fields null for live windows shorter than ~0.35 s.
        let short = report_with(Mode::Live, &[1000.0 / 60.0]).to_json();
        assert!(short.contains("\"refresh_ms\":16.667"), "{short}");
        assert!(short.contains("\"refresh_hz\":60.00"), "{short}");
        // No interval sample at all (a single frame) is the only null case.
        let single = report_with(Mode::Live, &[]).to_json();
        assert!(single.contains("\"refresh_ms\":null"), "{single}");
        assert!(single.contains("\"refresh_hz\":null"), "{single}");
        let timer = report_with(Mode::Timer, &[1000.0 / 60.0]).to_json();
        assert!(timer.contains("\"refresh_ms\":null"), "{timer}");
    }

    #[test]
    fn result_row_appends_the_lead_column() {
        let live = report(Mode::Live).to_row();
        let cells: Vec<&str> = live
            .strip_prefix("RESULT_ROW ")
            .expect("prefix")
            .split('|')
            .collect();
        assert_eq!(cells.len(), 16, "{cells:?}");
        assert_eq!(
            cells[13], "16.67",
            "interval is the measured refresh period"
        );
        assert_eq!(cells[15], "8.33", "the lead used is appended");
        let timer = report(Mode::Timer).to_row();
        let cells: Vec<&str> = timer
            .strip_prefix("RESULT_ROW ")
            .expect("prefix")
            .split('|')
            .collect();
        assert_eq!(cells.len(), 16, "{cells:?}");
        assert_eq!(cells[15], "-", "timer mode has no live lead");
    }
}

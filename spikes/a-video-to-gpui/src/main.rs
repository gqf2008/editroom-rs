//! Spike A — how fast can FFmpeg-decoded frames be pushed through a GPUI
//! window, and where do the milliseconds go?
//!
//! ```text
//! decoder thread : demux -> libavcodec (software) -> sws_scale -> pack
//!                                                       |
//!                                             bounded queue (back-pressure)
//!                                                       |
//! UI thread      : one paint per display refresh -> Window::paint_image (CPU -> GPU copy)
//! ```
//!
//! See `README.md` next to this crate for the reproduction commands and the
//! numbers measured on the reference machine.

mod args;
mod decoder;
mod modes;
mod report;
mod stats;
mod sysinfo;
mod view;

use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context as _;
use args::{Args, Mode};
use decoder::{Decoder, Probe, Sink};

/// The window never painted a frame (or the run hit its deadline), so the
/// numbers on screen are not a measurement.
const EXIT_NOTHING_PAINTED: i32 = 2;

/// VideoToolbox was requested but the decoder never produced hardware
/// frames (or the device could not be created): the run is not a hardware
/// measurement and prints no RESULT_ROW.
const EXIT_HW_NOT_ENGAGED: i32 = 3;

fn main() -> ExitCode {
    let code = match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("spike-a-video: {error:#}");
            1
        }
    };
    ExitCode::from(code as u8)
}

fn run() -> anyhow::Result<i32> {
    let args = Args::parse(std::env::args().skip(1))?;
    ffmpeg_next::init().context("initialising FFmpeg")?;
    let started = std::time::Instant::now();

    // `offscreen` takes a clip when one is given and falls back to synthetic frames.
    let probe = match &args.input {
        Some(path) if args.mode.needs_input() || args.mode == Mode::Offscreen => {
            Some(Probe::read(path)?)
        }
        _ => None,
    };
    let frame_size = probe
        .as_ref()
        .map_or(args.size, |probe| (probe.width, probe.height));

    // `seek` and `multi` open their own decoders inside `modes` (one per
    // stream for multi). They must run BEFORE the shared pipeline decoder
    // is spawned: spawning it as well ran an extra decode_loop at full speed
    // on the same file (Sink::Discard, no back-pressure), so multi actually
    // decoded with N+1 decoders and seek was timed against a busy machine.
    if matches!(args.mode, Mode::Seek | Mode::Multi) {
        let path = args.input.clone().context("--input is required")?;
        let extra = match args.mode {
            Mode::Seek => {
                let probe_ref = probe.as_ref().context("probing the input clip")?;
                report::Extra::Seek(modes::run_seek(
                    &args,
                    &path,
                    probe_ref.duration_s,
                    probe_ref.fps,
                )?)
            }
            // run() only takes this branch for seek and multi.
            _ => report::Extra::Multi(modes::run_multi(&args, &path)?),
        };
        let report = report::Report::new(
            args.clone(),
            probe,
            None,
            Default::default(),
            extra,
            started,
        );
        report.print();
        if report.hw_failed() {
            eprintln!(
                "spike-a-video: --hwaccel videotoolbox did not engage; this is not a hardware measurement"
            );
            return Ok(EXIT_HW_NOT_ENGAGED);
        }
        println!("{}", report.to_row());
        if args.json {
            println!("RESULT_JSON {}", report.to_json());
        }
        return Ok(0);
    }

    // Decoded frames cross a bounded queue whenever the UI shows them.
    let (sink, rx) = match args.mode {
        Mode::Realtime | Mode::Max => {
            let (tx, rx) = mpsc::sync_channel(args.queue);
            (Sink::Queue(tx), Some(rx))
        }
        Mode::Offscreen if probe.is_some() => {
            let (tx, rx) = mpsc::sync_channel(args.queue);
            (Sink::Queue(tx), Some(rx))
        }
        Mode::Decode | Mode::Seek | Mode::Multi | Mode::Upload | Mode::Offscreen => {
            (Sink::Discard, None)
        }
    };
    let decoder = if probe.is_some() && spawns_pipeline_decoder(args.mode) {
        Some(Decoder::spawn(&args, sink)?)
    } else {
        None
    };

    if args.mode.needs_window() {
        let stop = decoder
            .as_ref()
            .map_or(Default::default(), |decoder| decoder.stop.clone());
        view::run(args.clone(), stop, rx, frame_size, move |outcome| {
            finish(args, probe, Some(outcome), decoder, started)
        })?;
        // Only reached on platforms whose run loop hands control back on quit.
        return Ok(0);
    }
    // Headless: the decoder runs free for the whole window.
    std::thread::sleep(Duration::from_secs_f64(args.warmup + args.seconds));
    Ok(finish(args, probe, None, decoder, started))
}

/// Joins the decoder, prints the result and returns the process exit code.
fn finish(
    args: Args,
    probe: Option<Probe>,
    window: Option<view::Outcome>,
    decoder: Option<Decoder>,
    started: Instant,
) -> i32 {
    let decode = match decoder {
        Some(decoder) => decoder.finish(),
        None => Default::default(),
    };
    let report = report::Report::new(
        args.clone(),
        probe,
        window,
        decode,
        report::Extra::None,
        started,
    );
    report.print();
    // A run that measured nothing gets no result row: scripts must not
    // mistake it for a measurement.
    if report.never_painted() {
        eprintln!(
            "spike-a-video: no frame was painted; this mode needs an unlocked session and an awake display"
        );
        return EXIT_NOTHING_PAINTED;
    }
    if report.timed_out() {
        eprintln!("spike-a-video: the run ended on its watchdog, not on its measured window");
        return EXIT_NOTHING_PAINTED;
    }
    if report.hw_failed() {
        eprintln!(
            "spike-a-video: --hwaccel videotoolbox did not engage; this is not a hardware measurement"
        );
        return EXIT_HW_NOT_ENGAGED;
    }
    println!("{}", report.to_row());
    if args.json {
        println!("RESULT_JSON {}", report.to_json());
    }
    0
}

/// Modes that run the shared decoder thread (`Decoder::spawn` feeding a
/// sink). `seek` and `multi` open their decoders themselves and must not
/// additionally start the pipeline decoder.
fn spawns_pipeline_decoder(mode: Mode) -> bool {
    matches!(
        mode,
        Mode::Decode | Mode::Offscreen | Mode::Realtime | Mode::Max
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_streaming_modes_spawn_the_pipeline_decoder() {
        for mode in [Mode::Seek, Mode::Multi] {
            assert!(
                !spawns_pipeline_decoder(mode),
                "{mode:?} must not spawn the background pipeline decoder"
            );
        }
        for mode in [Mode::Decode, Mode::Offscreen, Mode::Realtime, Mode::Max] {
            assert!(
                spawns_pipeline_decoder(mode),
                "{mode:?} needs the pipeline decoder"
            );
        }
    }
}

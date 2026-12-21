//! Spike B — does a picture that follows the audio clock stay in step for a
//! minute, and how exactly?
//!
//! ```text
//! FFmpeg decode -> f32 stereo -> cpal output callback --- counts frames, stamps time
//!                                              |
//!                                    audio clock (heard(X))
//!                                              |
//! GPUI window: playhead at heard(frame time) -- per frame: playhead time - audio heard
//! ```
//!
//! See `README.md` next to this crate for the reproduction commands and the
//! numbers measured on the reference machine.

mod args;
mod audio;
mod lead;
mod machine;
mod pcm;
mod report;
mod stats;
mod view;

use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context as _;

/// Prints warnings and errors from GPUI, which has no logger of its own.
struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("gpui {}: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

/// No frame was produced, or the run ended on its watchdog.
const EXIT_NOTHING_PAINTED: i32 = 2;

fn main() -> ExitCode {
    let code = match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("spike-b-audio: {error:#}");
            1
        }
    };
    ExitCode::from(code as u8)
}

fn run() -> anyhow::Result<i32> {
    // GPUI reports trouble (fonts, rendering) through the `log` crate only.
    log::set_logger(&StderrLogger).ok();
    log::set_max_level(log::LevelFilter::Warn);
    let args = args::Args::parse(std::env::args().skip(1))?;
    ffmpeg_next::init().context("initialising FFmpeg")?;

    // Decode once, at the output device's rate, and scale to the wanted level.
    let rate = audio::default_output_rate()?;
    let mut pcm = pcm::decode(&args.input, rate)?;
    for sample in &mut pcm.samples {
        *sample *= args.gain;
    }
    let source_seconds = pcm.seconds();
    let decode_offset_ms = match &args.reference {
        Some(reference) => {
            let reference = pcm::decode(reference, rate)?;
            pcm::start_offset_ms(&reference, &pcm)
        }
        None => None,
    };

    let label_args = args.clone();
    let playback = audio::start(Arc::new(pcm), &args)?;
    let json = args.json;
    let info = playback.info.clone();
    let closure_info = info.clone();
    view::run(
        args,
        &info,
        info.latency,
        playback.clock.clone(),
        move |outcome| {
            let report = report::Report::new(
                label_args,
                outcome,
                closure_info,
                source_seconds,
                decode_offset_ms,
                &playback.clock,
            );
            report.print();
            // A run that measured nothing gets no result row (see the exit code).
            let code = if !report.valid() {
                eprintln!(
                    "spike-b-audio: no complete measurement; live mode needs an unlocked session"
                );
                EXIT_NOTHING_PAINTED
            } else {
                println!("{}", report.to_row());
                if json {
                    println!("RESULT_JSON {}", report.to_json());
                }
                0
            };
            // Stop the stream before the process goes away, on either path: the
            // exit that follows this closure would skip its Drop.
            drop(playback);
            code
        },
    )?;
    // Only reached on platforms whose run loop hands control back on quit.
    Ok(0)
}

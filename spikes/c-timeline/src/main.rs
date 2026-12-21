//! Spike C — how long does one GPUI timeline-canvas frame take with 500
//! clips on 3 video + 3 audio tracks while the playhead is dragged?
//!
//! See `README.md` next to this crate for the commands and numbers.

mod args;
mod model;
mod report;
mod sysinfo;
mod view;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use args::Args;
use model::Timeline;
use report::Report;

/// The window never painted a frame (or the run hit its deadline), so the
/// numbers are not a measurement.
const EXIT_NOTHING_PAINTED: i32 = 2;

fn main() -> ExitCode {
    let code = match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("spike-c-timeline: {error:#}");
            1
        }
    };
    ExitCode::from(code as u8)
}

fn run() -> anyhow::Result<i32> {
    let args = Args::parse(std::env::args().skip(1))?;
    let started = Instant::now();
    let timeline = Arc::new(Timeline::build(args.clips));
    let json = args.json;
    let finish_args = args.clone();
    let finish_timeline = Arc::clone(&timeline);
    view::run(args.clone(), timeline, move |outcome| {
        finish(finish_args, finish_timeline, json, outcome, started)
    })?;
    // Only reached on platforms whose run loop hands control back on quit.
    Ok(0)
}

/// Reports the run; returns the process exit code.
fn finish(
    args: Args,
    timeline: Arc<Timeline>,
    json: bool,
    outcome: view::Outcome,
    started: Instant,
) -> i32 {
    let report = Report::new(args, timeline, outcome, started);
    report.print();
    if report.never_painted() {
        eprintln!(
            "spike-c-timeline: no frame was painted; this mode needs an unlocked session and an awake display"
        );
        return EXIT_NOTHING_PAINTED;
    }
    if report.timed_out() {
        eprintln!("spike-c-timeline: the run ended on its watchdog, not on its measured window");
        return EXIT_NOTHING_PAINTED;
    }
    let row = report.to_row();
    println!("{row}");
    if json {
        println!("RESULT_JSON {}", report.to_json());
    }
    0
}

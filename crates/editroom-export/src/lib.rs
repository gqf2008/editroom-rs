//! Exporting an editroom project's timeline to an mp4 file by driving
//! `ffmpeg` as a separate process.
//!
//! The crate owns no codecs itself: it reads the project document
//! ([`editroom_project::Project`]), decides *how* the timeline can be
//! produced ([`plan`]), and runs the machine's `ffmpeg` binary to do it
//! ([`export`]), reporting progress and honouring cancellation. Which
//! encoders actually run is the user's ffmpeg's business — this crate never
//! links FFmpeg, so the licence terms of the product are untouched by
//! whatever the installed binary carries (`docs/ARCHITECTURE.md` §4.6, §8).
//!
//! ```no_run
//! use std::sync::atomic::AtomicBool;
//!
//! let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg installed");
//! let project = editroom_project::Project::load("holidays.room")
//!     .expect("project loads");
//! let plan = editroom_export::plan(&project, &ffmpeg)?;
//! for note in &plan.notes {
//!     eprintln!("{note}");
//! }
//! let cancelled = AtomicBool::new(false);
//! let report = editroom_export::export(&plan, &ffmpeg, "out.mp4".as_ref(),
//!     &mut |progress| eprintln!("{:.1}/{:.1}s", progress.out_time, progress.total),
//!     &cancelled)?;
//! println!("exported in {:?}", report.elapsed);
//! # Ok::<(), editroom_export::ExportError>(())
//! ```
//!
//! Two strategies, chosen by [`plan`]:
//!
//! - [`Strategy::StreamCopy`] when the export would be byte-for-byte the
//!   source's own packets: exactly one unmodified clip covering the whole
//!   range, at most its linked audio twin riding along, and source codecs
//!   mp4 can hold. Instant and lossless.
//! - [`Strategy::Reencode`] for everything else: all in-range video clips
//!   laid out in sequence (gaps become black inputs) at the project's size
//!   and frame rate, audible audio mixed at 48 kHz stereo, H.264 + AAC in
//!   mp4. On macOS the video encoder is `h264_videotoolbox`; a machine
//!   whose ffmpeg lacks it falls back to `libx264`.
//!
//! A timeline holding anything this phase cannot export — speed changes,
//! ramps, freezes, reversals, transitions, layered video, text/solid/image
//! clips, HDR projects, missing media — fails with
//! [`ExportError::Unsupported`] naming the clip, never with a silent
//! downgrade.
//!
//! The `ffprobe` beside the chosen ffmpeg reads files back
//! ([`ffprobe`], [`MediaSummary`]); the export report carries the output's
//! summary so callers can verify what was written.
//!
//! Module map: [`error`] the error type, `plan` strategy and command
//! building, `run` process management, `ffmpeg` binary lookup and probing.

#![forbid(unsafe_code)]

mod error;
mod ffmpeg;
mod plan;
mod run;

pub use error::{ExportError, Result};
pub use ffmpeg::{MediaSummary, StreamSummary, ffprobe, locate_ffmpeg};
pub use plan::{ExportPlan, Strategy, plan};
pub use run::{ExportProgress, ExportReport, export};

/// Capability level reported by the desktop shell's Phase 0 info panel
/// (`crates/editroom-app` prints it). Kept while the shell still calls it;
/// once the shell wires up the real export buttons this placeholder goes
/// away together with that call site.
pub fn exporter_capability() -> String {
    "export: ffmpeg-process (P1)".to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn shell_placeholder_still_reports() {
        assert!(super::exporter_capability().contains("ffmpeg-process"));
    }
}

//! Exporting an editroom project's timeline to an mp4 file by driving
//! `ffmpeg` as a separate process.
//!
//! The crate owns no codecs itself: it reads the project document
//! ([`editroom_project::Project`]), decides *how* the timeline can be
//! produced ([`plan`], or [`plan_with`] for loudness targets, multi-track
//! mixing, fade curves / EQ / ducking and reframed outputs), and runs the
//! machine's `ffmpeg` binary to do the encoding ([`export`]), reporting
//! progress and honouring cancellation. Which encoders actually run is the
//! user's ffmpeg's business — this crate never links the user's FFmpeg
//! binary, so the licence terms of the product are untouched by whatever
//! the installed binary carries (`docs/ARCHITECTURE.md` §4.6, §8).
//!
//! `plan_with` adds a Rust DSP audio render before ffmpeg runs: clips are
//! decoded to 48 kHz stereo through `editroom-media` (FFmpeg's LGPL
//! libraries, dynamically linked, the same decoder playback uses) and mixed
//! by `editroom-audio` (gains, fade curves, EQ, mute/solo, ducking, voice
//! isolation substitute, speed resampling), measured with EBU R128 and
//! normalised through a two-pass gain + true-peak limiter. The mixed WAV is
//! handed to ffmpeg as the audio input alongside the video graph, which can
//! reframe/crop the picture to 9:16, 1:1, 4:5 or any custom aspect.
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
//!   whose ffmpeg lacks it falls back to the BSD-licensed `libopenh264`
//!   (`libx264` is GPL and is never auto-selected).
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

mod audio;
mod error;
mod ffmpeg;
mod options;
mod paths;
mod plan;
mod run;

pub use audio::{
    AUDIO_MIX_ENCODER, AudioClipPlan, AudioRenderPlan, AudioRenderReport, AudioSink,
    AudioTrackPlan, WavFileWriter, WavPcm24Writer, render_audio, render_audio_to, render_audio_wav,
    render_audio_wav_pcm24, render_frames, write_wav_f32, write_wav_pcm24,
};
pub use error::{ExportError, Result};
pub use ffmpeg::{MediaSummary, StreamSummary, ffprobe, locate_ffmpeg};
pub use options::{
    Container, ExportOptions, Reframe, Shape, aac_bitrate_kbps, hevc_sample_entry_tag,
    keyframe_interval, videotoolbox_quality, vp9_crf,
};
pub use paths::paths_same;
pub use plan::{ExportPlan, Strategy, audio_render_plan, plan, plan_with};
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

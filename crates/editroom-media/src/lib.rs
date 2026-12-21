//! Media engine for editroom-rs: probing, software decode, scrubbing,
//! thumbnails, filmstrips, waveforms and audio decode on top of FFmpeg
//! (LGPL, dynamically linked). See `docs/ARCHITECTURE.md` §2 and §4.1.
//!
//! Layering rule: FFmpeg types and platform handles never leave this crate.
//! The public surface is plain value types (`MediaInfo`, `BgraFrame`,
//! `Waveform`, `Pcm`) plus `VideoDecoder`, a seekable video decoder that
//! always hands out display-ready BGRA frames. The playback engine
//! (`Player`) is declared here with its final API but arrives in the next
//! step; every one of its methods returns `Error::Unimplemented` until then.

mod audio;
pub mod bookmark;
mod clock;
mod engine;
mod error;
mod frame;
mod hw;
mod mix;
mod player;
mod pool;
mod probe;
mod ring;
mod timeline;
mod video;

pub use audio::{
    AudioChunk, AudioStream, ClipAudioReader, OutputDeviceInfo, Pcm, Waveform, decode_audio,
    decode_audio_stereo, default_output_device, default_output_format, waveform,
};
pub use error::{Error, Result};
pub use frame::BgraFrame;
pub use player::{Player, PlayerOptions, PlayerStats};
pub use probe::{AudioInfo, MediaInfo, Rational, VideoInfo, probe};
pub use timeline::{ClipMedia, Timeline, TimelineClip};
pub use video::{VideoBackend, VideoDecoder, filmstrip, thumbnail};

/// Phase 0 placeholder, still consumed by the shell (`editroom-app`) and the
/// exporter (`editroom-export`) for their status lines. It goes away when
/// those two move to the real engine APIs.
pub fn engine_capability() -> &'static str {
    "phase0-placeholder"
}

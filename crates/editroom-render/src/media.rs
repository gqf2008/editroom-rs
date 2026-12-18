//! A [`FrameProvider`] that decodes media files from disk: ordinary video
//! through `editroom-media`'s seekable `VideoDecoder` (FFmpeg, BGRA), and
//! alpha-carrying overlays (ProRes 4444, HEVC-with-alpha, images, or any
//! file `VideoDecoder` refuses) through [`crate::alpha`]'s FFmpeg pipe so
//! their real alpha channel reaches the compositor. Fallbacks (for example
//! HEVC alpha on an FFmpeg decoder without alpha output) are recorded in
//! [`MediaProvider::notes`], never silently ignored.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use editroom_media::{VideoBackend, VideoDecoder};

use crate::alpha::{decode_frame_with_alpha, probe_alpha};
use crate::compositor::FrameProvider;
use crate::error::RenderError;
use crate::frame::Frame;
use crate::spec::{LayerSource, RenderLayer};

enum Slot {
    Video(Box<VideoDecoder>),
    Pipe,
    Failed,
}

/// Decodes media layers for the compositor. One decoder per layer id, kept
/// across frames so sequential export does not reopen files.
pub struct MediaProvider {
    ffmpeg: Option<PathBuf>,
    slots: HashMap<String, Slot>,
    notes: Vec<String>,
}

impl MediaProvider {
    /// `ffmpeg` overrides the binary found by [`editroom_export::locate_ffmpeg`]
    /// (only needed for alpha/pipe decoding).
    pub fn new(ffmpeg: Option<PathBuf>) -> MediaProvider {
        MediaProvider {
            ffmpeg,
            slots: HashMap::new(),
            notes: Vec::new(),
        }
    }

    /// Fallback / capability notes recorded while decoding (e.g. HEVC alpha
    /// decoded opaque), in order of discovery.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    fn record_note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    fn ensure_slot(&mut self, key: &str, path: &str) {
        if self.slots.contains_key(key) {
            return;
        }
        if self.ffmpeg.is_none() {
            self.ffmpeg = editroom_export::locate_ffmpeg();
        }
        let ffmpeg = self.ffmpeg.clone();
        if let Some(ffmpeg_path) = &ffmpeg
            && let Ok(probe) = probe_alpha(Path::new(path), ffmpeg_path)
        {
            let alpha_candidate =
                probe.alpha_format || probe.hevc_alpha_signal || probe.codec == "hevc";
            if alpha_candidate {
                if let Some(note) = probe.note {
                    self.record_note(format!("{key}: {note}"));
                }
                self.slots.insert(key.to_string(), Slot::Pipe);
                return;
            }
        }
        match VideoDecoder::open(Path::new(path), VideoBackend::Software) {
            Ok(decoder) => {
                self.slots
                    .insert(key.to_string(), Slot::Video(Box::new(decoder)));
            }
            Err(error) => {
                if ffmpeg.is_some() {
                    self.slots.insert(key.to_string(), Slot::Pipe);
                } else {
                    self.record_note(format!("{key}: cannot open {path}: {error}"));
                    self.slots.insert(key.to_string(), Slot::Failed);
                }
            }
        }
    }
}

impl FrameProvider for MediaProvider {
    fn frame_at(&mut self, layer: &RenderLayer, source_time: f64) -> Option<Frame> {
        let LayerSource::Media { path } = &layer.source else {
            return None;
        };
        if path.is_empty() {
            return None;
        }
        let key = layer.id.clone();
        let path = path.clone();
        self.ensure_slot(&key, &path);
        let mut slot = self.slots.remove(&key)?;
        let result = match &mut slot {
            Slot::Video(decoder) => {
                let time =
                    Duration::try_from_secs_f64(source_time.max(0.0)).unwrap_or(Duration::ZERO);
                match decoder.frame_at(time) {
                    Ok(bgra) => Frame::from_bgra(bgra.width, bgra.height, bgra.data),
                    Err(error) => {
                        self.record_note(format!(
                            "{key}: decode at {source_time:.3}s failed: {error}"
                        ));
                        None
                    }
                }
            }
            Slot::Pipe => {
                let ffmpeg = self.ffmpeg.clone();
                match ffmpeg {
                    Some(ffmpeg) => {
                        match decode_frame_with_alpha(
                            Path::new(&path),
                            source_time.max(0.0),
                            &ffmpeg,
                        ) {
                            Ok(decoded) => {
                                if let Some(note) = decoded.note {
                                    self.record_note(format!("{key}: {note}"));
                                }
                                Some(decoded.frame)
                            }
                            Err(error) => {
                                self.record_note(format!("{key}: alpha decode failed: {error}"));
                                None
                            }
                        }
                    }
                    None => {
                        self.record_note(format!("{key}: no ffmpeg available for {path}"));
                        None
                    }
                }
            }
            Slot::Failed => None,
        };
        self.slots.insert(key, slot);
        result
    }
}

/// Convenience: decode one frame of any file into a `Frame`. With `ffmpeg`
/// this goes through the alpha-aware pipe decoder; without it through
/// `editroom-media`'s `VideoDecoder`.
pub fn decode_single_frame(
    path: &Path,
    time: f64,
    ffmpeg: Option<&Path>,
) -> Result<Frame, RenderError> {
    if let Some(ffmpeg) = ffmpeg {
        return decode_frame_with_alpha(path, time, ffmpeg).map(|d| d.frame);
    }
    let mut decoder = VideoDecoder::open(path, VideoBackend::Software)
        .map_err(|e| RenderError::Decode(format!("{}: {e}", path.display())))?;
    let bgra = decoder
        .frame_at(Duration::try_from_secs_f64(time.max(0.0)).unwrap_or(Duration::ZERO))
        .map_err(|e| RenderError::Decode(format!("{}: {e}", path.display())))?;
    Frame::from_bgra(bgra.width, bgra.height, bgra.data)
        .ok_or_else(|| RenderError::Decode("decoded frame has wrong size".into()))
}

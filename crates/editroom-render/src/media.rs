//! A [`FrameProvider`] that decodes media files from disk: ordinary video
//! through `editroom-media`'s seekable `VideoDecoder` (FFmpeg, BGRA), and
//! alpha-carrying overlays (ProRes 4444, HEVC-with-alpha, images with an
//! alpha pixel format, or any file `VideoDecoder` refuses) through
//! [`crate::alpha`]'s FFmpeg pipe so their real alpha channel reaches the
//! compositor. The `ffprobe` stream probe and the HEVC capability check are
//! cached per layer (once, not per frame); the per-frame FFmpeg decode stays
//! a subprocess (one per frame, noted as a limitation in REPORT.md).
//! Fallbacks (for example HEVC alpha on an FFmpeg decoder without alpha
//! output) are recorded in [`MediaProvider::notes`], never silently ignored.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use editroom_media::{VideoBackend, VideoDecoder};

use crate::alpha::{
    AlphaProbe, HevcAlphaSupport, decode_frame_with_probe, hevc_alpha_capability, probe_alpha,
};
use crate::compositor::FrameProvider;
use crate::error::RenderError;
use crate::frame::Frame;
use crate::spec::{LayerSource, RenderLayer};

enum Slot {
    Video(Box<VideoDecoder>),
    /// FFmpeg pipe decode with the stream probe cached once per layer;
    /// `hevc_support` is the one-time `ffmpeg -decoders` check.
    Pipe {
        probe: Option<AlphaProbe>,
        hevc_support: Option<HevcAlphaSupport>,
    },
    Failed,
}

/// Upper bound on recorded notes (deduplicated); beyond it one truncation
/// note is recorded so repeated per-frame failures cannot grow unbounded.
const MAX_NOTES: usize = 32;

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
    /// decoded opaque, an empty media path, notes truncation), in order of
    /// discovery.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    fn record_note(&mut self, note: String) {
        if self.notes.contains(&note) {
            return;
        }
        if self.notes.len() < MAX_NOTES {
            self.notes.push(note);
        } else if !self
            .notes
            .iter()
            .any(|existing| existing.starts_with("notes truncated"))
        {
            self.notes
                .push(format!("notes truncated after {MAX_NOTES} entries"));
        }
    }

    fn record_alpha_notes(&mut self, key: &str, probe: &AlphaProbe) {
        if let Some(note) = &probe.note {
            self.record_note(format!("{key}: {note}"));
        }
    }

    fn hevc_support_for(&self, probe: &AlphaProbe) -> Option<HevcAlphaSupport> {
        if probe.codec == "hevc" {
            self.ffmpeg.as_ref().map(|f| hevc_alpha_capability(f))
        } else {
            None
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
        let mut probed: Option<AlphaProbe> = None;
        if let Some(ffmpeg_path) = &ffmpeg {
            match probe_alpha(Path::new(path), ffmpeg_path) {
                Ok(probe) => {
                    let alpha_candidate =
                        probe.alpha_format || probe.hevc_alpha_signal || probe.codec == "hevc";
                    if alpha_candidate {
                        let hevc_support = self.hevc_support_for(&probe);
                        self.record_alpha_notes(key, &probe);
                        self.slots.insert(
                            key.to_string(),
                            Slot::Pipe {
                                probe: Some(probe),
                                hevc_support,
                            },
                        );
                        return;
                    }
                    probed = Some(probe);
                }
                Err(error) => {
                    self.record_note(format!("{key}: ffprobe failed ({error}); trying decoder"));
                }
            }
        }
        match VideoDecoder::open(Path::new(path), VideoBackend::Software) {
            Ok(decoder) => {
                self.slots
                    .insert(key.to_string(), Slot::Video(Box::new(decoder)));
            }
            Err(error) => {
                if ffmpeg.is_some() {
                    let hevc_support = probed.as_ref().and_then(|p| self.hevc_support_for(p));
                    if let Some(probe) = &probed {
                        self.record_alpha_notes(key, probe);
                    }
                    self.slots.insert(
                        key.to_string(),
                        Slot::Pipe {
                            probe: probed,
                            hevc_support,
                        },
                    );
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
            let key = layer.id.clone();
            self.record_note(format!(
                "{key}: media layer has an empty path; layer skipped"
            ));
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
            Slot::Pipe {
                probe,
                hevc_support,
            } => {
                let ffmpeg = self.ffmpeg.clone();
                match ffmpeg {
                    Some(ffmpeg) => {
                        if probe.is_none() {
                            match probe_alpha(Path::new(&path), &ffmpeg) {
                                Ok(fresh) => {
                                    if hevc_support.is_none() && fresh.codec == "hevc" {
                                        *hevc_support = Some(hevc_alpha_capability(&ffmpeg));
                                    }
                                    self.record_alpha_notes(&key, &fresh);
                                    *probe = Some(fresh);
                                }
                                Err(error) => {
                                    self.record_note(format!(
                                        "{key}: alpha probe failed on {path}: {error}"
                                    ));
                                    self.slots.insert(key, slot);
                                    return None;
                                }
                            }
                        }
                        let active_probe = probe.as_ref().expect("probe filled above");
                        match decode_frame_with_probe(
                            Path::new(&path),
                            source_time.max(0.0),
                            &ffmpeg,
                            active_probe,
                            hevc_support.as_ref(),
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
        return crate::alpha::decode_frame_with_alpha(path, time, ffmpeg).map(|d| d.frame);
    }
    let mut decoder = VideoDecoder::open(path, VideoBackend::Software)
        .map_err(|e| RenderError::Decode(format!("{}: {e}", path.display())))?;
    let bgra = decoder
        .frame_at(Duration::try_from_secs_f64(time.max(0.0)).unwrap_or(Duration::ZERO))
        .map_err(|e| RenderError::Decode(format!("{}: {e}", path.display())))?;
    Frame::from_bgra(bgra.width, bgra.height, bgra.data)
        .ok_or_else(|| RenderError::Decode("decoded frame has wrong size".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::RenderLayer;

    #[test]
    fn empty_media_path_is_recorded_and_skipped() {
        let mut provider = MediaProvider::new(None);
        let layer = RenderLayer::media("m", "", 0.0, 1.0);
        assert!(provider.frame_at(&layer, 0.0).is_none());
        assert!(
            provider.notes().iter().any(|n| n.contains("empty path")),
            "empty path note: {:?}",
            provider.notes()
        );
    }

    #[test]
    fn notes_are_deduplicated_and_capped() {
        let mut provider = MediaProvider::new(None);
        for _ in 0..5 {
            provider.record_note("same".into());
        }
        assert_eq!(provider.notes().len(), 1, "duplicates collapsed");
        for i in 0..100 {
            provider.record_note(format!("note {i}"));
        }
        assert!(
            provider.notes().len() <= MAX_NOTES + 1,
            "notes bounded: {}",
            provider.notes().len()
        );
        assert!(
            provider
                .notes()
                .iter()
                .any(|n| n.starts_with("notes truncated")),
            "truncation marker present"
        );
    }
}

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
use crate::reverse::{ReverseBufferConfig, ReverseStore};
use crate::source::SourceClock;
use crate::spec::{LayerSource, RenderLayer};

enum Slot {
    Video(Box<VideoDecoder>),
    /// A reversed layer's prefetched frames (decoded once, forwards); a
    /// lookup outside the buffered window falls back to a direct decoder.
    Reversed {
        store: ReverseStore,
        fallback: Option<Box<VideoDecoder>>,
    },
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
    reverse_config: ReverseBufferConfig,
}

impl MediaProvider {
    /// `ffmpeg` overrides the binary found by [`editroom_export::locate_ffmpeg`]
    /// (only needed for alpha/pipe decoding).
    pub fn new(ffmpeg: Option<PathBuf>) -> MediaProvider {
        MediaProvider {
            ffmpeg,
            slots: HashMap::new(),
            notes: Vec::new(),
            reverse_config: ReverseBufferConfig::default(),
        }
    }

    /// Same as [`MediaProvider::new`] with a reversed-clip buffer config
    /// (memory budget and optional external spill directory).
    pub fn with_reverse_config(
        ffmpeg: Option<PathBuf>,
        reverse_config: ReverseBufferConfig,
    ) -> MediaProvider {
        MediaProvider {
            ffmpeg,
            slots: HashMap::new(),
            notes: Vec::new(),
            reverse_config,
        }
    }

    /// Sets the reversed-clip buffer config (memory budget / spill dir).
    pub fn set_reverse_config(&mut self, reverse_config: ReverseBufferConfig) {
        self.reverse_config = reverse_config;
    }

    /// The active reversed-clip buffer config.
    pub fn reverse_config(&self) -> &ReverseBufferConfig {
        &self.reverse_config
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

    fn ensure_slot(&mut self, layer: &RenderLayer, key: &str, path: &str) {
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
        // Reversed clips: decode the needed source window once, forwards,
        // into the bounded buffer instead of seeking backwards per frame.
        if layer.reversed
            && let Some(length) = layer.source_length
        {
            let window = reverse_window(layer, length);
            match ReverseStore::build(Path::new(path), window, &self.reverse_config) {
                Ok(store) => {
                    if store.spilled_frames() > 0 {
                        let note = format!(
                            "{key}: reverse buffer spilled {} of {} frames ({} bytes) to {}",
                            store.spilled_frames(),
                            store.frame_count(),
                            store.spilled_bytes(),
                            store
                                .spill_path()
                                .and_then(|p| p.parent())
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "?".into())
                        );
                        eprintln!("editroom-render: {note}");
                        self.record_note(note);
                    }
                    self.slots.insert(
                        key.to_string(),
                        Slot::Reversed {
                            store,
                            fallback: None,
                        },
                    );
                    return;
                }
                Err(error) => {
                    let note = format!(
                        "{key}: reverse buffer unavailable ({error}); falling back to per-frame backward seek"
                    );
                    eprintln!("editroom-render: {note}");
                    self.record_note(note);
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

/// The source-time window a reversed layer needs from its file: the
/// mirrored forward range of the clip plus a 1 s pad for transition
/// lead-in/out, clamped to the file length.
fn reverse_window(layer: &RenderLayer, length: f64) -> (f64, f64) {
    let clock = SourceClock {
        start: layer.start,
        source_start: layer.source_start,
        speed: layer.speed,
        ramp: layer.ramp,
        freeze: layer.freeze,
        reversed: false,
        source_length: None,
    };
    let f0 = clock.source_time(layer.start);
    let f1 = clock.source_time(layer.end());
    let (a, b) = if f0 <= f1 { (f0, f1) } else { (f1, f0) };
    let pad = 1.0;
    (
        (length - b - pad).max(0.0),
        (length - a + pad).min(length.max(0.0)),
    )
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
        self.ensure_slot(layer, &key, &path);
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
            Slot::Reversed { store, fallback } => {
                if let Some(frame) = store.frame_at(source_time) {
                    Some(frame)
                } else {
                    // Outside the prefetched window (e.g. a transition's
                    // lead-in/out): decode that frame directly.
                    if fallback.is_none() {
                        match VideoDecoder::open(Path::new(&path), VideoBackend::Software) {
                            Ok(decoder) => *fallback = Some(Box::new(decoder)),
                            Err(error) => {
                                self.record_note(format!(
                                    "{key}: reverse fallback decoder failed: {error}"
                                ));
                                self.slots.insert(key, slot);
                                return None;
                            }
                        }
                    }
                    let time =
                        Duration::try_from_secs_f64(source_time.max(0.0)).unwrap_or(Duration::ZERO);
                    match fallback
                        .as_mut()
                        .expect("fallback decoder opened above")
                        .frame_at(time)
                    {
                        Ok(bgra) => Frame::from_bgra(bgra.width, bgra.height, bgra.data),
                        Err(error) => {
                            self.record_note(format!(
                                "{key}: reverse fallback decode at {source_time:.3}s failed: {error}"
                            ));
                            None
                        }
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
    fn reversed_layer_uses_the_prefetch_buffer_and_records_overflow_fallback() {
        use std::process::Command;
        let Some(ffmpeg) = editroom_export::locate_ffmpeg() else {
            panic!("ffmpeg required for the reversed media test");
        };
        let dir =
            std::env::temp_dir().join(format!("editroom-reverse-provider-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("step.mp4");
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x64:r=10:d=2.0,geq=lum='min(235,N*12)':cb=128:cr=128",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&clip)
            .status()
            .expect("encode fixture");
        assert!(status.success(), "fixture encode failed");
        let mut layer = RenderLayer::media("rev", clip.to_string_lossy().into_owned(), 0.0, 1.0);
        layer.reversed = true;
        layer.source_length = Some(2.0);

        // Buffered path: mirrored source times (2.0 - forward) give frames in
        // reverse order, the later timeline time showing the brighter source.
        let mut provider = MediaProvider::with_reverse_config(
            Some(ffmpeg.clone()),
            ReverseBufferConfig {
                max_memory_bytes: 64 * 1024 * 1024,
                spill_dir: None,
            },
        );
        let first = provider.frame_at(&layer, 1.9).expect("late mirrored frame");
        let later = provider
            .frame_at(&layer, 0.1)
            .expect("early mirrored frame");
        assert!(
            first.get(10, 10).r > later.get(10, 10).r + 0.3,
            "reversed time 1.9 -> source 0.1 (dark), reversed 0.1 -> source 1.9 (bright): {:?} vs {:?}",
            first.get(10, 10),
            later.get(10, 10)
        );

        // Over-budget without a spill dir: note recorded, direct backward
        // seek still returns the same picture.
        let mut small = MediaProvider::with_reverse_config(
            Some(ffmpeg),
            ReverseBufferConfig {
                max_memory_bytes: 64 * 64 * 4,
                spill_dir: None,
            },
        );
        let frame = small.frame_at(&layer, 1.9).expect("fallback frame");
        assert!(frame.get(10, 10).r > 0.3);
        assert!(
            small
                .notes()
                .iter()
                .any(|n| n.contains("reverse buffer unavailable")),
            "overflow note recorded: {:?}",
            small.notes()
        );
        let _ = std::fs::remove_dir_all(&dir);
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

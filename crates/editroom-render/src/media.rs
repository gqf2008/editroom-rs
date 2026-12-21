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
//!
//! Reversed clips of ordinary (non-alpha) video — H.264, and HEVC once its
//! first frame decodes opaque — use the bounded prefetch buffer in
//! [`crate::reverse`] unless its config is disabled (zero memory budget):
//! the store is built once per layer, not per frame. Alpha-carrying layers
//! (an alpha pixel format, HEVC with an alpha signal, or an HEVC stream
//! whose first decoded frame really carries alpha) stay on the per-frame
//! FFmpeg pipe path, because `VideoDecoder` returns an opaque BGRA picture
//! and would silently drop their transparency. An opaque HEVC stream is
//! told apart from an alpha one by the pixel format FFmpeg's decoder outputs
//! (`yuva420p` for Apple's HEVC-with-alpha, `yuv420p` for ordinary HEVC),
//! never by pixel values: an alpha stream's first frame may be fully opaque.
//! The probe result is cached process-wide per (path, size, mtime) so
//! preview revisions do not spawn ffmpeg again for the same file.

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
    /// How many times a reversed-clip prefetch store was built (attempted)
    /// by this provider. Zero when the reverse config is disabled; one per
    /// reversed layer otherwise (diagnostics/tests).
    reverse_builds: u64,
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
            reverse_builds: 0,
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
            reverse_builds: 0,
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

    /// How many reversed-clip prefetch stores this provider has built (or
    /// attempted to build) so far: zero when the config is disabled, one per
    /// reversed layer once built. Diagnostics/tests.
    pub fn reverse_builds(&self) -> u64 {
        self.reverse_builds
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
                    let mut alpha_layer = probe.alpha_format || probe.hevc_alpha_signal;
                    let mut hevc_support = None;
                    if probe.codec == "hevc" && !alpha_layer {
                        // A plain HEVC stream may still carry Apple's alpha
                        // plane (ffprobe reports yuv420p, no side data).
                        // Decide by the decoder's output pixel format: an
                        // alpha plane (yuva420p) keeps the alpha pipe path;
                        // an opaque decoder output uses the regular decoder
                        // (and the reversed-clip prefetch buffer). Pixel
                        // values are not trustworthy (the first frame may be
                        // fully opaque). A failed probe stays conservative.
                        match hevc_decoder_output_pix_fmt(Path::new(path), ffmpeg_path) {
                            Ok(output_fmt) if crate::alpha::pix_fmt_has_alpha(&output_fmt) => {
                                alpha_layer = true;
                                hevc_support = self.hevc_support_for(&probe);
                                self.record_note(format!(
                                    "{key}: HEVC decoder output has an alpha plane ({output_fmt}); using the alpha pipe path"
                                ));
                            }
                            Ok(output_fmt) => {
                                let target = if layer.reversed && !self.reverse_config.is_disabled()
                                {
                                    "the reversed-clip prefetch buffer"
                                } else {
                                    "the regular decoder"
                                };
                                self.record_note(format!(
                                    "{key}: HEVC stream decoded opaque ({output_fmt} decoder output, no alpha plane); using {target}"
                                ));
                            }
                            Err(error) => {
                                alpha_layer = true;
                                hevc_support = self.hevc_support_for(&probe);
                                self.record_note(format!(
                                    "{key}: HEVC decoder output format probe failed ({error}); keeping the alpha pipe path"
                                ));
                            }
                        }
                    }
                    if alpha_layer {
                        let hevc_support = hevc_support.or_else(|| self.hevc_support_for(&probe));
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
        // A disabled config (zero budget) skips the store entirely — the
        // per-frame preview paths must not decode the whole clip or spill.
        if layer.reversed
            && let Some(length) = layer.source_length
            && !self.reverse_config.is_disabled()
        {
            let window = reverse_window(layer, length);
            self.reverse_builds += 1;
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

/// Key of the HEVC decoder-output pixel-format cache: (absolute media path,
/// file size, mtime nanos, absolute ffmpeg path). The ffmpeg path is part
/// of the key so two ffmpeg builds (or a replaced binary) do not share a
/// decoder's answer.
type HevcOutputCacheKey = (PathBuf, u64, u128, PathBuf);

fn hevc_cache_key(path: &Path, ffmpeg: &Path) -> HevcOutputCacheKey {
    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let media = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let ffmpeg = std::path::absolute(ffmpeg).unwrap_or_else(|_| ffmpeg.to_path_buf());
    (media, size, mtime, ffmpeg)
}

/// Looks `key` up in `cache`, else runs `probe` and stores only a
/// successful result: a transient failure (busy subprocess, missing file, a
/// broken ffmpeg path) is retried on the next call instead of sticking.
/// Bounded: cleared past 128 entries.
fn cached_hevc_output_pix_fmt<F>(
    cache: &std::sync::Mutex<HashMap<HevcOutputCacheKey, String>>,
    key: HevcOutputCacheKey,
    probe: F,
) -> std::result::Result<String, String>
where
    F: FnOnce() -> std::result::Result<String, String>,
{
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&key)
    {
        return Ok(hit.clone());
    }
    let result = probe();
    if let Ok(value) = &result
        && let Ok(mut guard) = cache.lock()
    {
        if guard.len() >= 128 {
            guard.clear();
        }
        guard.insert(key, value.clone());
    }
    result
}

/// Process-wide cache of HEVC decoder-output pixel formats, keyed by
/// (absolute media path, file size, mtime nanos, absolute ffmpeg path):
/// probing spawns ffmpeg once per file and ffmpeg build rather than once
/// per provider (every preview revision creates a provider). Only
/// successful probes are cached; past 128 entries the cache clears.
fn hevc_decoder_output_pix_fmt(path: &Path, ffmpeg: &Path) -> std::result::Result<String, String> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<HevcOutputCacheKey, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = hevc_cache_key(path, ffmpeg);
    cached_hevc_output_pix_fmt(cache, key, || {
        crate::alpha::decoder_output_pix_fmt(path, ffmpeg).map_err(|e| e.to_string())
    })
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

    fn make_step_clip(ffmpeg: &Path, path: &Path, seconds: f64, step: u32) {
        use std::process::Command;
        let filter = format!(
            "color=c=black:s=64x64:r=10:d={seconds},geq=lum='min(235,N*{step})':cb=128:cr=128"
        );
        let status = Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &filter,
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(path)
            .status()
            .expect("run ffmpeg");
        assert!(status.success(), "fixture encode failed");
    }

    #[test]
    fn reversed_provider_builds_the_buffer_once_and_disabled_config_never_builds() {
        let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg required");
        let dir =
            std::env::temp_dir().join(format!("editroom-reverse-once-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("step.mp4");
        make_step_clip(&ffmpeg, &clip, 2.0, 12);
        let mut layer = RenderLayer::media("rev", clip.to_string_lossy().into_owned(), 0.0, 1.0);
        layer.reversed = true;
        layer.source_length = Some(2.0);

        // Repeated frame requests reuse the one store built on the first
        // call: no per-frame forward decode.
        let mut provider = MediaProvider::with_reverse_config(
            Some(ffmpeg.clone()),
            ReverseBufferConfig {
                max_memory_bytes: 64 * 1024 * 1024,
                spill_dir: None,
            },
        );
        let _ = provider.frame_at(&layer, 1.9).expect("first frame");
        let _ = provider.frame_at(&layer, 0.1).expect("second frame");
        let _ = provider.frame_at(&layer, 1.5).expect("third frame");
        assert_eq!(provider.reverse_builds, 1, "store built once across calls");

        // Disabled config (zero budget): preview-style providers never build
        // a store and never create a spill file.
        let spill_dir = dir.join("spill");
        std::fs::create_dir_all(&spill_dir).expect("spill dir");
        let mut preview = MediaProvider::with_reverse_config(
            Some(ffmpeg),
            ReverseBufferConfig {
                max_memory_bytes: 0,
                spill_dir: Some(spill_dir.clone()),
            },
        );
        let first = preview.frame_at(&layer, 1.9).expect("direct frame 1");
        let second = preview.frame_at(&layer, 1.9).expect("direct frame 2");
        assert_eq!(first.data, second.data);
        assert_eq!(preview.reverse_builds, 0, "disabled config builds no store");
        assert!(
            std::fs::read_dir(&spill_dir)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(true),
            "no spill file written by the disabled config"
        );
        assert!(
            !preview.notes().iter().any(|n| n.contains("reverse buffer")),
            "disabled config records no reverse-buffer note: {:?}",
            preview.notes()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A small opaque HEVC fixture (10 fps step ramp, 2 s). Uses libx265
    /// when present (GPL encoder, fixture data only), else
    /// hevc_videotoolbox; returns false when neither is available.
    fn make_hevc_step_clip(ffmpeg: &Path, path: &Path) -> bool {
        use std::process::Command;
        let encoders = Command::new(ffmpeg)
            .args(["-hide_banner", "-encoders"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default();
        let filter = "color=c=black:s=64x64:r=10:d=2.0,geq=lum='min(235,N*12)':cb=128:cr=128";
        let mut args: Vec<&str> = vec![
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            filter,
        ];
        if encoders.contains("libx265") {
            args.extend([
                "-c:v",
                "libx265",
                "-preset",
                "veryfast",
                "-x265-params",
                "log-level=error:keyint=10:min-keyint=10",
                "-pix_fmt",
                "yuv420p",
                "-tag:v",
                "hvc1",
            ]);
        } else if encoders.contains("hevc_videotoolbox") {
            args.extend([
                "-c:v",
                "hevc_videotoolbox",
                "-pix_fmt",
                "yuv420p",
                "-tag:v",
                "hvc1",
            ]);
        } else {
            return false;
        }
        Command::new(ffmpeg)
            .args(&args)
            .arg(path)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[test]
    fn opaque_hevc_uses_the_regular_decoder_and_the_reverse_prefetch_buffer() {
        let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg required");
        let dir =
            std::env::temp_dir().join(format!("editroom-reverse-hevc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("step_hevc.mp4");
        if !make_hevc_step_clip(&ffmpeg, &clip) {
            eprintln!("no HEVC encoder available; skipping opaque HEVC test");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let probe = probe_alpha(&clip, &ffmpeg).expect("probe hevc");
        assert_eq!(probe.codec, "hevc");
        assert!(
            !probe.alpha_format && !probe.hevc_alpha_signal,
            "opaque fixture"
        );

        // Non-reversed opaque HEVC: the regular VideoDecoder path, same
        // bytes as a direct decoder, with an explanatory note (no alpha
        // fallback note).
        let mut plain = RenderLayer::media("hevc", clip.to_string_lossy().into_owned(), 0.0, 1.0);
        plain.reversed = false;
        let mut provider = MediaProvider::new(Some(ffmpeg.clone()));
        let frame = provider.frame_at(&plain, 0.5).expect("hevc frame");
        let mut direct = VideoDecoder::open(&clip, VideoBackend::Software).expect("direct open");
        let expected = direct
            .frame_at(Duration::from_millis(500))
            .expect("direct decode");
        assert_eq!(
            frame.data, expected.data,
            "opaque HEVC matches direct decode"
        );
        assert!(
            provider
                .notes()
                .iter()
                .any(|n| n.contains("HEVC stream decoded opaque") && n.contains("regular decoder")),
            "opaque HEVC note: {:?}",
            provider.notes()
        );
        assert!(
            !provider
                .notes()
                .iter()
                .any(|n| n.contains("not supported") || n.contains("HEVC alpha")),
            "no alpha fallback note for an opaque HEVC stream: {:?}",
            provider.notes()
        );

        // Reversed opaque HEVC: the bounded prefetch buffer (built once),
        // byte-identical to a direct backward seek for both sampled times.
        let mut layer = RenderLayer::media("hevc", clip.to_string_lossy().into_owned(), 0.0, 1.0);
        layer.reversed = true;
        layer.source_length = Some(2.0);
        let mut provider = MediaProvider::with_reverse_config(
            Some(ffmpeg.clone()),
            ReverseBufferConfig {
                max_memory_bytes: 64 * 1024 * 1024,
                spill_dir: None,
            },
        );
        // The provider takes source time (the compositor's SourceClock
        // mirrors reversed timeline time); sample inside the buffered window
        // and compare each lookup byte-for-byte with a direct decoder seek.
        for source_time in [0.1_f64, 1.9, 0.5] {
            let buffered = provider
                .frame_at(&layer, source_time)
                .expect("buffered frame");
            let mut direct =
                VideoDecoder::open(&clip, VideoBackend::Software).expect("direct open");
            let expected = direct
                .frame_at(Duration::try_from_secs_f64(source_time).unwrap_or(Duration::ZERO))
                .expect("direct frame");
            assert_eq!(
                buffered.data, expected.data,
                "buffered HEVC frame at source {source_time} is byte-identical to direct seek"
            );
        }
        assert_eq!(provider.reverse_builds, 1, "HEVC store built once");
        assert!(
            provider
                .notes()
                .iter()
                .any(|n| n.contains("using the reversed-clip prefetch buffer")),
            "note names the prefetch buffer: {:?}",
            provider.notes()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hevc_with_an_alpha_plane_stays_on_the_alpha_pipe_path() {
        use std::process::Command;
        let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg required");
        let dir = std::env::temp_dir().join(format!(
            "editroom-reverse-hevc-alpha-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("alpha_hevc.mov");
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red@0.5:s=64x64:d=0.5:r=10,format=rgba",
                "-c:v",
                "hevc_videotoolbox",
                "-alpha_quality",
                "0.75",
                "-pix_fmt",
                "ayuv",
                "-tag:v",
                "hvc1",
            ])
            .arg(&clip)
            .status();
        let encoded = status.map(|s| s.success()).unwrap_or(false)
            && std::fs::metadata(&clip)
                .map(|m| m.len() > 0)
                .unwrap_or(false);
        if !encoded {
            eprintln!("hevc_videotoolbox alpha unavailable; skipping HEVC alpha path test");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let probe = probe_alpha(&clip, &ffmpeg).expect("probe hevc alpha");
        if probe.codec != "hevc" {
            eprintln!("fixture is not an HEVC stream; skipping");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let mut layer =
            RenderLayer::media("hevc-alpha", clip.to_string_lossy().into_owned(), 0.0, 0.4);
        layer.reversed = true;
        layer.source_length = Some(0.4);
        let mut provider = MediaProvider::with_reverse_config(
            Some(ffmpeg),
            ReverseBufferConfig {
                max_memory_bytes: 64 * 1024 * 1024,
                spill_dir: None,
            },
        );
        let frame = provider.frame_at(&layer, 0.0).expect("alpha frame");
        assert!(
            frame.get(32, 32).a < 0.9,
            "alpha layer keeps its transparency through the pipe path: {:?}",
            frame.get(32, 32)
        );
        assert_eq!(
            provider.reverse_builds, 0,
            "an HEVC alpha layer never builds a prefetch store"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hevc_alpha_with_an_opaque_first_frame_stays_on_the_alpha_pipe_path() {
        use std::process::Command;
        // Regression for the first-frame pixel heuristic: frame 0 is fully
        // opaque (alpha 255) while later frames carry alpha 128. ffprobe
        // reports yuv420p with no side data; only the decoder's output pixel
        // format (yuva420p) shows the alpha plane.
        let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg required");
        let dir =
            std::env::temp_dir().join(format!("editroom-hevc-late-alpha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("late_alpha.mov");
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x64:d=0.5:r=10,format=rgba,geq=r='255':g=0:b=0:a='if(gt(T,0.15),128,255)'",
                "-c:v",
                "hevc_videotoolbox",
                "-alpha_quality",
                "0.75",
                "-pix_fmt",
                "ayuv",
                "-tag:v",
                "hvc1",
            ])
            .arg(&clip)
            .status();
        let encoded = status.map(|s| s.success()).unwrap_or(false)
            && std::fs::metadata(&clip)
                .map(|m| m.len() > 0)
                .unwrap_or(false);
        if !encoded {
            eprintln!("hevc_videotoolbox alpha unavailable; skipping late-alpha test");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let output_fmt =
            crate::alpha::decoder_output_pix_fmt(&clip, &ffmpeg).expect("decoder output format");
        assert!(
            crate::alpha::pix_fmt_has_alpha(&output_fmt),
            "decoder output format has an alpha plane: {output_fmt}"
        );
        let mut layer =
            RenderLayer::media("late-alpha", clip.to_string_lossy().into_owned(), 0.0, 0.5);
        layer.reversed = true;
        layer.source_length = Some(0.5);
        let mut provider = MediaProvider::with_reverse_config(
            Some(ffmpeg),
            ReverseBufferConfig {
                max_memory_bytes: 64 * 1024 * 1024,
                spill_dir: None,
            },
        );
        // First frame: opaque, as the fixture encodes it.
        let first = provider.frame_at(&layer, 0.0).expect("first frame");
        assert!(
            first.get(32, 32).a > 0.9,
            "fixture frame 0 is fully opaque: {:?}",
            first.get(32, 32)
        );
        // Later frame: the alpha plane must still reach the compositor.
        let later = provider.frame_at(&layer, 0.3).expect("later frame");
        assert!(
            later.get(32, 32).a < 0.9,
            "alpha plane kept even though frame 0 was opaque: {:?}",
            later.get(32, 32)
        );
        assert_eq!(
            provider.reverse_builds, 0,
            "an HEVC stream with an alpha plane never enters the prefetch buffer"
        );
        assert!(
            provider.notes().iter().any(|n| n.contains("alpha plane")),
            "note names the decoder-output alpha plane: {:?}",
            provider.notes()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reversed_outside_the_window_uses_the_fallback_decoder_for_the_exact_frame() {
        let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg required");
        let dir =
            std::env::temp_dir().join(format!("editroom-reverse-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("ramp.mp4");
        make_step_clip(&ffmpeg, &clip, 4.0, 5);
        // 4 s clip, 1 s reversed layer from source 0..1 -> mirrored window
        // [4-1-1, 4+1] clamped = [2.0, 4.0]. A 1.5 s transition tail asks
        // for mirrored source time 4 - 2.5 = 1.5, outside the window.
        let mut layer = RenderLayer::media("rev", clip.to_string_lossy().into_owned(), 0.0, 1.0);
        layer.reversed = true;
        layer.source_length = Some(4.0);
        let mut provider = MediaProvider::with_reverse_config(
            Some(ffmpeg.clone()),
            ReverseBufferConfig {
                max_memory_bytes: 64 * 1024 * 1024,
                spill_dir: None,
            },
        );
        // Inside the window: served by the buffer.
        let buffered = provider.frame_at(&layer, 3.0).expect("buffered frame");
        // Outside the window (more than the 1 s pad): must not clamp to the
        // window's first frame; the fallback decodes source time 1.5.
        let fallback = provider.frame_at(&layer, 1.5).expect("fallback frame");
        let mut direct = VideoDecoder::open(&clip, VideoBackend::Software).expect("direct open");
        let expected = direct
            .frame_at(Duration::from_secs_f64(1.5))
            .expect("direct decode");
        assert_eq!(
            fallback.data, expected.data,
            "out-of-window lookup decodes the exact frame via fallback"
        );
        assert!(
            fallback.get(10, 10).r < buffered.get(10, 10).r - 0.1,
            "fallback frame (1.5 s) is darker than the buffered 3.0 s frame: {:?} vs {:?}",
            fallback.get(10, 10),
            buffered.get(10, 10)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hevc_output_format_cache_skips_errors_and_keys_the_ffmpeg_path() {
        type Cache = std::sync::Mutex<HashMap<HevcOutputCacheKey, String>>;
        let cache: Cache = std::sync::Mutex::new(HashMap::new());
        let key = |ffmpeg: &str| {
            (
                PathBuf::from("/media/clip.mov"),
                10,
                1,
                PathBuf::from(ffmpeg),
            )
        };
        let mut probes = 0;
        // A successful probe is cached: the second lookup does not probe.
        let first = cached_hevc_output_pix_fmt(&cache, key("/opt/a/ffmpeg"), || {
            probes += 1;
            Ok("yuv420p".to_string())
        });
        assert_eq!(first.as_deref(), Ok("yuv420p"));
        let second = cached_hevc_output_pix_fmt(&cache, key("/opt/a/ffmpeg"), || {
            probes += 1;
            Ok("should not run".to_string())
        });
        assert_eq!(probes, 1);
        assert_eq!(second.as_deref(), Ok("yuv420p"));
        // A transient error is NOT cached: the next call probes again and
        // can succeed.
        let third = cached_hevc_output_pix_fmt(&cache, key("/opt/b/ffmpeg"), || {
            probes += 1;
            Err("busy".to_string())
        });
        assert_eq!(probes, 2);
        assert!(third.is_err());
        let fourth = cached_hevc_output_pix_fmt(&cache, key("/opt/b/ffmpeg"), || {
            probes += 1;
            Ok("yuva420p".to_string())
        });
        assert_eq!(probes, 3);
        assert_eq!(fourth.as_deref(), Ok("yuva420p"));
        // The ffmpeg path is part of the key: another binary probes again.
        let other = cached_hevc_output_pix_fmt(&cache, key("/usr/bin/ffmpeg"), || {
            probes += 1;
            Ok("yuvj420p".to_string())
        });
        assert_eq!(probes, 4);
        assert_eq!(other.as_deref(), Ok("yuvj420p"));
        assert_eq!(cache.lock().expect("cache").len(), 3);
        // The cache key separates two ffmpeg paths for the same file.
        assert_ne!(
            hevc_cache_key(Path::new("/media/clip.mov"), Path::new("/opt/a/ffmpeg")),
            hevc_cache_key(Path::new("/media/clip.mov"), Path::new("/opt/b/ffmpeg"))
        );
        // Bounded: past 128 entries the cache clears instead of growing.
        for i in 0..140u64 {
            let k = (
                PathBuf::from(format!("/media/{i}.mov")),
                i,
                u128::from(i),
                PathBuf::from("/opt/ffmpeg"),
            );
            let _ = cached_hevc_output_pix_fmt(&cache, k, || Ok("yuv420p".to_string()));
        }
        assert!(cache.lock().expect("cache").len() <= 128);
    }
}

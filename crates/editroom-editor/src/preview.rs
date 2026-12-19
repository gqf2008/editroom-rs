//! Composed preview frames: the timeline as the compositor renders it at a
//! time `t` (grades, LUTs, transitions, overlays, text, freeze/speed/reverse),
//! through `editroom_render::render_spec_from_project` + `Compositor`.
//!
//! The compositor is expensive to build (it validates the spec, loads and
//! bakes `.cube` LUTs into 33³ tables and keeps rasterised text), so the
//! editor holds one [`PreviewCache`] keyed by [`Editor::revision`] and
//! rebuilds it only when the document changed. The media provider is created
//! per call (`MediaProvider` owns FFmpeg decoders, which are not `Send`, and
//! `Editor` stays `Send` for the MCP worker); the compositor's LUT bake and
//! text cache persist. Playback compositing in the app (`backend/preview_worker.rs`)
//! keeps one buffered `MediaProvider` per revision instead, so reversed
//! clips are prefetched into memory once per revision there; this editor
//! path is the per-frame still/scrub path and keeps the reversed-clip
//! prefetch buffer off (direct per-frame decoding, no whole-clip decode).
//!
//! Cost per frame is the CPU compositor's: a 1080p graded layer takes on the
//! order of 100–200 ms on one core (see `docs/evidence/p2/render/REPORT.md`),
//! so this is a still/scrub preview path, not a real-time playback path.
//! One call on a changed revision also pays `Compositor::new` (LUT bake)
//! once.

use editroom_render::{
    Compositor, Frame, MediaProvider, ReverseBufferConfig, render_spec_from_project,
};

use crate::Editor;
use crate::error::EditorError;

/// One composed preview frame: BGRA8, straight alpha, rows tightly packed —
/// the same layout as [`editroom_media::BgraFrame`] and the compositor's
/// [`Frame`].
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes in B, G, R, A order.
    pub data: Vec<u8>,
}

impl PreviewFrame {
    /// Converts to the media crate's display frame type (timestamp `t`).
    pub fn to_bgra_frame(&self, t: f64) -> editroom_media::BgraFrame {
        let pts =
            std::time::Duration::try_from_secs_f64(t.max(0.0)).unwrap_or(std::time::Duration::ZERO);
        editroom_media::BgraFrame {
            width: self.width,
            height: self.height,
            data: self.data.clone(),
            pts,
        }
    }

    /// The mean absolute per-channel difference (0…255) between two frames
    /// of the same size; `None` when their sizes differ.
    pub fn mean_abs_diff(&self, other: &PreviewFrame) -> Option<f64> {
        if self.width != other.width
            || self.height != other.height
            || self.data.len() != other.data.len()
            || self.data.is_empty()
        {
            return None;
        }
        let sum: u64 = self
            .data
            .iter()
            .zip(&other.data)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        Some(sum as f64 / self.data.len() as f64)
    }

    fn from_render(frame: Frame) -> PreviewFrame {
        PreviewFrame {
            width: frame.width,
            height: frame.height,
            data: frame.data,
        }
    }
}

/// The cached compositor for one document revision, plus the non-fatal
/// notes recorded on the last rendered frame.
pub(crate) struct PreviewCache {
    revision: u64,
    compositor: Compositor,
    /// Source-colour probe notes from the revision's build: kept every frame
    /// instead of being overwritten by the per-frame provider/compositor
    /// notes.
    probe_notes: Vec<String>,
    notes: Vec<String>,
}

impl Editor {
    /// Renders the composed preview at timeline time `t` (seconds): every
    /// visible video track, its grade/LUT, transitions, overlays, titles,
    /// freeze/speed/ramp/reversed source clocks, exactly as the composed
    /// export renders it at the sequence size.
    ///
    /// The compositor (with its baked LUTs and text cache) is cached on the
    /// editor and rebuilt only when the document's revision changes (any
    /// edit or undo); a fresh media provider decodes each call's sources.
    /// Time outside the timeline renders the background (black).
    ///
    /// Errors: a non-finite `t`; a project the renderer refuses (zero size,
    /// bad numbers, an unreadable `.cube` look, a font that cannot be
    /// rasterised); media that cannot be decoded is skipped by the renderer
    /// and recorded in [`Editor::preview_notes`].
    pub fn render_preview_at(&mut self, t: f64) -> Result<PreviewFrame, EditorError> {
        if !t.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "preview time is not a number ({t})"
            )));
        }
        let revision = self.revision();
        let stale = self
            .preview
            .as_ref()
            .is_none_or(|cache| cache.revision != revision);
        if stale {
            let mut spec = render_spec_from_project(&self.project)?;
            let mut notes = Vec::new();
            if let Some(ffmpeg) = editroom_export::locate_ffmpeg() {
                notes.extend(editroom_render::probe_source_colors(&mut spec, &ffmpeg));
            }
            let compositor = Compositor::new(spec)?;
            self.preview = Some(PreviewCache {
                revision,
                compositor,
                probe_notes: notes.clone(),
                notes,
            });
        }
        let cache = self
            .preview
            .as_mut()
            .expect("the preview cache was just built");
        // This editor preview path is a per-call still/scrub render: the
        // provider cannot be cached on `Editor` (FFmpeg decoders are not
        // `Send`, and `Editor` must stay `Send`), so a buffered store would
        // be rebuilt on every call. Keep the reversed-clip prefetch buffer
        // off here (direct per-frame decoding, no spill); the app's playback
        // preview worker reuses a memory-budgeted provider per revision.
        let mut provider =
            MediaProvider::with_reverse_config(None, ReverseBufferConfig::disabled());
        let frame = cache.compositor.render_frame(t, &mut provider)?;
        let mut notes: Vec<String> = cache.probe_notes.clone();
        for note in cache.compositor.notes().iter().chain(provider.notes()) {
            if !notes.contains(note) {
                notes.push(note.clone());
            }
        }
        cache.notes = notes;
        Ok(PreviewFrame::from_render(frame))
    }

    /// Non-fatal notes from the renderer's last preview build: unknown
    /// reversed length fallbacks, undecodable media, HEVC alpha fallbacks,
    /// empty media paths (deduplicated, bounded). Empty before the first
    /// frame or when nothing was skipped.
    pub fn preview_notes(&self) -> Vec<String> {
        let Some(cache) = &self.preview else {
            return Vec::new();
        };
        cache.notes.clone()
    }
}

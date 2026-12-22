//! Composed preview frames: the timeline as the compositor renders it at a
//! time `t` (grades, LUTs, transitions, overlays, text, freeze/speed/reverse),
//! through `editroom_render::render_spec_from_project` + `Compositor`.
//!
//! The compositor is expensive to build (it validates the spec, loads and
//! bakes `.cube` LUTs into 33³ tables and keeps rasterised text), so the
//! editor holds one [`PreviewCache`] keyed by [`Editor::revision`] and the
//! caption overlay ([`Editor::render_preview_at_with_captions`]) and
//! rebuilds it only when either changed. The media provider is created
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
//! once. The source-colour probe (one ffprobe per media path) is cached
//! separately in [`PreviewProbeCache`] and reused when a rebuild is only
//! about the caption overlay (same revision, ffmpeg and media layers), so
//! transcripts arriving do not re-run ffprobe for every asset.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editroom_render::{
    CaptionOverlay, Compositor, Frame, LayerSource, MediaProvider, RenderSpec, ReverseBufferConfig,
    SourceColor, probe_source_color, probe_source_colors_with, render_spec_from_project,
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
    /// The caption overlay the compositor was built with (`None` for a
    /// caption-free preview): the cache key's other half, because a new
    /// overlay (e.g. transcripts arriving after the document revision last
    /// moved) does not change the revision.
    captions: Option<CaptionOverlay>,
    compositor: Compositor,
    /// Source-colour probe notes from the revision's build: kept every frame
    /// instead of being overwritten by the per-frame provider/compositor
    /// notes.
    probe_notes: Vec<String>,
    notes: Vec<String>,
}

/// Cached source-colour probe results for the preview across compositor
/// rebuilds. The probe depends only on the ffmpeg binary, the media layers
/// whose source colour is unspecified (their ids name the notes) and their
/// paths: an overlay-only rebuild has the same inputs and reuses the
/// results without starting ffprobe, while a document revision change (or a
/// different layer set) builds a fresh cache and probes again.
pub(crate) struct PreviewProbeCache {
    revision: u64,
    ffmpeg: PathBuf,
    /// `(layer id, path)` of every media layer the probe resolves, in spec
    /// order: the complete probe input set (layer ids are part of the key
    /// because the notes name them).
    sources: Vec<(String, String)>,
    /// Per-path result: the source colour, or the failure text used in the
    /// note.
    results: HashMap<PathBuf, std::result::Result<SourceColor, String>>,
}

// Counts real probe invocations in tests (per thread; the tests in this
// module run on separate threads).
#[cfg(test)]
thread_local! {
    static PROBE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Editor {
    /// Fills the source colours of `spec`'s media layers, reusing the cached
    /// probe results when nothing that affects the probe changed since the
    /// last preview build: the document `revision`, the ffmpeg binary and
    /// the exact set of media layers to resolve (layer id + path). A caption
    /// overlay rebuild changes none of those and does not run ffprobe
    /// again; any edit bumps the revision and probes again. The notes are
    /// identical either way.
    fn probe_preview_source_colors(
        &mut self,
        spec: &mut RenderSpec,
        revision: u64,
        ffmpeg: &Path,
    ) -> Vec<String> {
        let sources: Vec<(String, String)> = spec
            .layers
            .iter()
            .filter_map(|layer| match &layer.source {
                LayerSource::Media { path } if !path.is_empty() && layer.source_color.is_none() => {
                    Some((layer.id.clone(), path.clone()))
                }
                _ => None,
            })
            .collect();
        let reusable = self.preview_probe.as_ref().is_some_and(|cache| {
            cache.revision == revision && cache.ffmpeg == ffmpeg && cache.sources == sources
        });
        if !reusable {
            self.preview_probe = Some(PreviewProbeCache {
                revision,
                ffmpeg: ffmpeg.to_path_buf(),
                sources,
                results: HashMap::new(),
            });
        }
        let cache = self
            .preview_probe
            .as_mut()
            .expect("the probe cache was just ensured");
        probe_source_colors_with(spec, |path| {
            if let Some(result) = cache.results.get(path) {
                return result.clone();
            }
            #[cfg(test)]
            PROBE_CALLS.with(|calls| calls.set(calls.get() + 1));
            let result = probe_source_color(path, ffmpeg).map_err(|error| error.to_string());
            cache.results.insert(path.to_path_buf(), result.clone());
            result
        })
    }

    /// Renders the composed preview at timeline time `t` (seconds): every
    /// visible video track, its grade/LUT, transitions, overlays, titles,
    /// freeze/speed/ramp/reversed source clocks, exactly as the composed
    /// export renders it at the sequence size.
    ///
    /// The compositor (with its baked LUTs and text cache) is cached on the
    /// editor and rebuilt only when the document's revision or the caption
    /// overlay changes (any edit or undo); a fresh media provider decodes
    /// each call's sources.
    /// Time outside the timeline renders the background (black).
    ///
    /// Errors: a non-finite `t`; a project the renderer refuses (zero size,
    /// bad numbers, an unreadable `.cube` look, a font that cannot be
    /// rasterised); media that cannot be decoded is skipped by the renderer
    /// and recorded in [`Editor::preview_notes`].
    pub fn render_preview_at(&mut self, t: f64) -> Result<PreviewFrame, EditorError> {
        self.render_preview_at_with_captions(t, None)
    }

    /// [`Editor::render_preview_at`] with caption blocks drawn over the
    /// picture: `caption_blocks` (laid out by
    /// `editroom_project::captions::CaptionLayout::blocks`) go through the
    /// same `editroom_render::caption_overlay` → `RenderSpec::captions`
    /// entry the composed export uses, so the project's caption track
    /// supplies the style and a hidden track (or no blocks) draws nothing.
    /// The cached compositor is rebuilt when the document revision or the
    /// caption overlay changed; a rebuild caused only by the overlay reuses
    /// the cached source-colour probe results (no ffprobe per asset);
    /// `None` is the caption-free preview.
    pub fn render_preview_at_with_captions(
        &mut self,
        t: f64,
        caption_blocks: Option<&[editroom_project::CaptionBlock]>,
    ) -> Result<PreviewFrame, EditorError> {
        if !t.is_finite() {
            return Err(EditorError::Unsupported(format!(
                "preview time is not a number ({t})"
            )));
        }
        let captions = caption_blocks
            .and_then(|blocks| editroom_render::caption_overlay(&self.project, blocks.to_vec()));
        let revision = self.revision();
        let stale = self
            .preview
            .as_ref()
            .is_none_or(|cache| cache.revision != revision || cache.captions != captions);
        if stale {
            let mut spec = render_spec_from_project(&self.project)?;
            spec.captions = captions.clone();
            let mut notes = Vec::new();
            if let Some(ffmpeg) = editroom_export::locate_ffmpeg() {
                notes.extend(self.probe_preview_source_colors(&mut spec, revision, &ffmpeg));
            }
            let compositor = Compositor::new(spec)?;
            self.preview = Some(PreviewCache {
                revision,
                captions,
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

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::captions::{CaptionBlock, CaptionStyle, CaptionTrack, CaptionWord};
    use editroom_project::{AssetId, ClipId, Project, Rgba};

    fn scratch(name: &str) -> std::path::PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-editor-tests"));
        let dir = base.join("editroom-editor-preview-tests").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// Pixels whose brightest channel is clearly lit (the caption's white
    /// words over the black solid).
    fn bright_pixels(frame: &PreviewFrame) -> usize {
        frame
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0].max(pixel[1]).max(pixel[2]) > 128)
            .count()
    }

    fn caption_blocks() -> Vec<CaptionBlock> {
        vec![CaptionBlock {
            clip_id: ClipId::new_v4(),
            asset_id: AssetId::new_v4(),
            start: 0.0,
            end: 4.0,
            words: vec![CaptionWord {
                start: 0.0,
                end: 4.0,
                text: "Hello captions".into(),
                source: 0.0,
                covers: Vec::new(),
            }],
        }]
    }

    #[test]
    fn preview_draws_caption_blocks_and_drops_them_for_a_hidden_track() {
        let dir = scratch("captions");
        let mut project = Project::new(320, 180, 10.0);
        let solid = project.add_solid_clip(0.0).expect("solid");
        let clip = project
            .clips
            .iter_mut()
            .find(|clip| clip.id == solid)
            .expect("solid clip");
        clip.color = Rgba::BLACK;
        project.captions = Some(CaptionTrack {
            hidden: false,
            style: CaptionStyle {
                size: 90.0,
                outline: false,
                highlight: false,
                ..CaptionStyle::default()
            },
            other: Default::default(),
        });
        let room = dir.join("captions.room");
        project.save(&room).expect("save project");
        let mut editor = Editor::open(&room).expect("open project");

        let blocks = caption_blocks();
        // Without blocks (the plain preview) the frame is the black solid.
        let plain = editor.render_preview_at(1.0).expect("plain preview");
        assert_eq!(bright_pixels(&plain), 0, "no caption pixels without blocks");
        // The same revision rendered with the caption blocks draws them.
        let captioned = editor
            .render_preview_at_with_captions(1.0, Some(&blocks))
            .expect("captioned preview");
        assert!(
            bright_pixels(&captioned) > 20,
            "caption pixels: {}",
            bright_pixels(&captioned)
        );
        // Back to no blocks with the revision unchanged: the cache rebuilds
        // on the overlay and the caption pixels disappear.
        let plain_again = editor.render_preview_at(1.0).expect("plain again");
        assert_eq!(bright_pixels(&plain_again), 0);
        // A hidden caption track draws nothing even with blocks.
        editor.set_captions_hidden(true).expect("hide captions");
        let hidden = editor
            .render_preview_at_with_captions(1.0, Some(&blocks))
            .expect("hidden preview");
        assert_eq!(bright_pixels(&hidden), 0, "hidden track draws no captions");
    }
    /// Issue 44: the source-colour probe (one ffprobe per media path) must
    /// not run again when the preview compositor is rebuilt only because
    /// the caption overlay changed, but a document revision change must
    /// probe again — and the probe notes stay the same either way.
    #[test]
    fn source_colour_probe_is_reused_across_overlay_rebuilds_and_rerun_on_a_revision() {
        if editroom_export::locate_ffmpeg().is_none() {
            eprintln!("skipping: no ffmpeg to probe source colours with");
            return;
        }
        let dir = scratch("probe-cache");
        let mut project = Project::new(320, 180, 10.0);
        let missing = dir.join("missing-source.mp4");
        let asset_id = AssetId::new_v4();
        project.assets.push(editroom_project::MediaAsset {
            id: asset_id,
            path: missing.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name: "missing-source".into(),
            kind: editroom_project::MediaKind::Video,
            duration: 2.0,
            width: 320,
            height: 180,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let track_id = project.video_tracks[0].id;
        project.clips.push(editroom_project::Clip {
            id: ClipId::new_v4(),
            track_id,
            kind: editroom_project::ClipKind::Video,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 2.0,
            ..Default::default()
        });
        project.captions = Some(CaptionTrack {
            hidden: false,
            style: CaptionStyle {
                size: 90.0,
                outline: false,
                highlight: false,
                ..CaptionStyle::default()
            },
            other: Default::default(),
        });
        let room = dir.join("probe-cache.room");
        project.save(&room).expect("save project");
        let mut editor = Editor::open(&room).expect("open project");
        let blocks = caption_blocks();
        let reset_calls = || PROBE_CALLS.with(|calls| calls.set(0));
        let calls = || PROBE_CALLS.with(|calls| calls.get());

        reset_calls();
        let frame = editor
            .render_preview_at_with_captions(0.5, Some(&blocks))
            .expect("first preview");
        assert_eq!((frame.width, frame.height), (320, 180));
        let first_probes = calls();
        assert!(
            first_probes >= 1,
            "the media layer's source colour is probed"
        );
        let notes = editor.preview_notes();
        assert!(
            notes
                .iter()
                .any(|note| note.contains("source colour probe failed")),
            "the failed probe is reported: {notes:?}"
        );

        // Overlay-only change (same revision): the compositor rebuilds, but
        // the probe inputs are unchanged, so ffprobe does not run again and
        // the cached probe note is still reported.
        reset_calls();
        editor.render_preview_at(0.5).expect("plain preview");
        assert_eq!(
            calls(),
            0,
            "an overlay-only rebuild must reuse the cached probe results"
        );
        let notes = editor.preview_notes();
        assert!(
            notes
                .iter()
                .any(|note| note.contains("source colour probe failed")),
            "the cached probe note is kept: {notes:?}"
        );

        // A document revision change invalidates the cache: probe again.
        reset_calls();
        editor.set_captions_hidden(true).expect("hide captions");
        editor
            .render_preview_at_with_captions(0.5, Some(&blocks))
            .expect("preview after edit");
        assert_eq!(
            calls(),
            first_probes,
            "a revision change probes every media layer again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

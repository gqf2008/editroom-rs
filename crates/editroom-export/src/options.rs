//! Export options beyond the plain P1 mp4 path: output shape / reframing
//! (the original `ExportSettings.Shape` + `reframe` crop centre),
//! loudness target, container choices and audio-mix processing.
//!
//! `plan(project, ffmpeg)` keeps its P1 behaviour unchanged; the richer
//! recipe is [`crate::plan_with`].

use std::path::Path;

use editroom_project::{ExportCodec, ExportQuality};

/// The output picture's shape, matching `ExportSettings.Shape` in the
/// original `Exporter.swift`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Keep the sequence's own aspect ratio (optionally at another height).
    Original,
    /// Vertical 9:16.
    Vertical,
    /// Square 1:1.
    Square,
    /// Portrait 4:5.
    Portrait,
    /// Any aspect ratio, given as `width : height`; with [`Reframe::height`]
    /// the output is scaled to that height, otherwise the exact pixel size.
    Custom { width: u32, height: u32 },
}

impl Shape {
    /// Height over width, or `None` for the sequence's own shape.
    pub fn tallness(&self) -> Option<f64> {
        match self {
            Shape::Original => None,
            Shape::Vertical => Some(16.0 / 9.0),
            Shape::Square => Some(1.0),
            Shape::Portrait => Some(5.0 / 4.0),
            Shape::Custom { width, height } => {
                if *width > 0 && *height > 0 {
                    Some(f64::from(*height) / f64::from(*width))
                } else {
                    None
                }
            }
        }
    }

    /// Human label (the original's menu titles).
    pub fn label(&self) -> String {
        match self {
            Shape::Original => "Sequence shape".to_string(),
            Shape::Vertical => "Vertical 9:16".to_string(),
            Shape::Square => "Square 1:1".to_string(),
            Shape::Portrait => "Portrait 4:5".to_string(),
            Shape::Custom { width, height } => format!("{width}:{height}"),
        }
    }
}

/// Output shape, size and crop centre — `ExportSettings.shape`,
/// `ExportSettings.height` and `ExportSettings.reframe`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reframe {
    pub shape: Shape,
    /// Output height for `Original`/`Custom`, the short side for the tall
    /// shapes (`ExportSettings.height`).
    pub height: Option<u32>,
    /// Which part of the picture to keep when cropping, 0…1 across.
    pub center_x: f64,
    /// 0…1 down (top = 0).
    pub center_y: f64,
}

impl Default for Reframe {
    fn default() -> Self {
        Reframe {
            shape: Shape::Original,
            height: None,
            center_x: 0.5,
            center_y: 0.5,
        }
    }
}

impl Reframe {
    /// The exported pixel size, matching `ExportSettings.renderSize(for:)`:
    /// every side is even and at least 2 px.
    pub fn render_size(&self, project_width: u32, project_height: u32) -> (u32, u32) {
        fn even(v: f64) -> u32 {
            ((v / 2.0).round() * 2.0).max(2.0) as u32
        }
        let pw = f64::from(project_width.max(1));
        let ph = f64::from(project_height.max(1));
        match self.shape {
            Shape::Custom { width, height } if width > 0 && height > 0 => {
                if let Some(h) = self.height {
                    let w = f64::from(h) * f64::from(width) / f64::from(height);
                    (even(w), even(f64::from(h)))
                } else {
                    (even(f64::from(width)), even(f64::from(height)))
                }
            }
            Shape::Original => {
                let h = f64::from(self.height.unwrap_or(project_height));
                let w = h * pw / ph;
                (even(w), even(h))
            }
            other => {
                let tall = other.tallness().unwrap_or(1.0);
                let short = f64::from(self.height.unwrap_or(project_width.min(project_height)));
                (even(short), even(short * tall))
            }
        }
    }

    /// Whether the output crops the sequence's picture (`ExportSettings.crops`):
    /// the output aspect differs from the sequence's by more than 0.001 —
    /// the same tolerance as the original `CompositionBuilder.build` reframe
    /// branch and `editroom_render::reframe::cover_canvas` (a cross-check
    /// test in `editroom-render` asserts the two agree).
    pub fn crops(&self, project_width: u32, project_height: u32) -> bool {
        let (w, h) = self.render_size(project_width, project_height);
        let out_aspect = f64::from(w) / f64::from(h.max(1));
        let project_aspect = f64::from(project_width.max(1)) / f64::from(project_height.max(1));
        (out_aspect - project_aspect).abs() > 0.001
    }

    /// The canvas to scale the sequence onto and the top-down crop offset,
    /// the same maths as `CompositionBuilder.build`'s `reframe` branch:
    /// scale the sequence to cover the output, then take the output-sized
    /// window centred (clamped) around `(center_x, center_y)`.
    /// Keep in sync with `editroom_render::reframe::cover_canvas` (cross-check
    /// test `reframe::tests::cover_canvas_agrees_with_the_export_crate`).
    /// Returns `(canvas_width, canvas_height, offset_x, offset_y)`.
    pub fn canvas_and_offset(
        &self,
        project_width: u32,
        project_height: u32,
    ) -> (u32, u32, u32, u32) {
        let (rw, rh) = self.render_size(project_width, project_height);
        if !self.crops(project_width, project_height) {
            return (rw, rh, 0, 0);
        }
        let pa = f64::from(project_width.max(1)) / f64::from(project_height.max(1));
        let oa = f64::from(rw) / f64::from(rh.max(1));
        let (cw, ch) = if pa > oa {
            ((f64::from(rh) * pa).round() as u32, rh)
        } else {
            (rw, (f64::from(rw) / pa).round() as u32)
        };
        let cx = if self.center_x.is_finite() {
            self.center_x.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let cy = if self.center_y.is_finite() {
            self.center_y.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let ox =
            (cx * f64::from(cw) - f64::from(rw) / 2.0).clamp(0.0, f64::from(cw.saturating_sub(rw)));
        let oy =
            (cy * f64::from(ch) - f64::from(rh) / 2.0).clamp(0.0, f64::from(ch.saturating_sub(rh)));
        (cw.max(rw), ch.max(rh), ox.round() as u32, oy.round() as u32)
    }
}

/// Output container. Each picks an encoder path the machine's ffmpeg has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Container {
    /// MP4 (H.264 + AAC, `+faststart`).
    #[default]
    Mp4,
    /// QuickTime MOV (H.264 + AAC).
    Mov,
    /// Matroska MKV (H.264 + AAC).
    Mkv,
    /// WebM (VP9/VP8 + Opus/Vorbis).
    Webm,
}

impl Container {
    /// The container matching a file extension (lower-case), if any.
    pub fn from_path(path: &Path) -> Option<Container> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "mp4" | "m4v" => Some(Container::Mp4),
            "mov" => Some(Container::Mov),
            "mkv" => Some(Container::Mkv),
            "webm" => Some(Container::Webm),
            _ => None,
        }
    }

    /// The canonical file extension.
    pub fn extension(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mov => "mov",
            Container::Mkv => "mkv",
            Container::Webm => "webm",
        }
    }
}

/// Everything `plan_with` can change relative to `plan`: container,
/// loudness target / true-peak ceiling, reframing and whether the audio
/// stream is included.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    pub container: Container,
    /// Target integrated loudness in LUFS; `None` leaves levels as they are.
    pub loudness_lufs: Option<f64>,
    /// True-peak ceiling in dBTP; `None` uses the lossy default (−1.5).
    pub true_peak_db: Option<f64>,
    pub reframe: Reframe,
    /// Include the mixed audio stream (default true).
    pub include_audio: bool,
    /// Video codec for the re-encode (the export sheet's `codec`): H.264
    /// (VideoToolbox → libopenh264) or HEVC (VideoToolbox only — the GPL
    /// x265 encoders are never used). Used by `plan_with`; the P1 `plan()`
    /// path (and `audio_render_plan`, which only builds the audio mix)
    /// ignores it.
    pub codec: ExportCodec,
    /// Quality tier (the export sheet's `quality`): mapped to each
    /// encoder's rate control (VideoToolbox constant quality, libopenh264
    /// bitrate/cap) and the AAC bitrate (256k high / 160k web) by
    /// `plan_with`; the P1 `plan()` path ignores it (fixed high tier).
    pub quality: ExportQuality,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            container: Container::Mp4,
            loudness_lufs: None,
            true_peak_db: None,
            reframe: Reframe::default(),
            include_audio: true,
            codec: ExportCodec::H264,
            quality: ExportQuality::High,
        }
    }
}

impl ExportOptions {
    /// The true-peak ceiling to use: the explicit one, or the lossy default.
    pub fn ceiling_db(&self) -> f64 {
        self.true_peak_db
            .unwrap_or(crate::audio::DEFAULT_TRUE_PEAK_DBTP)
    }
}

// The export sheet's quality tier mapped to each encoder's rate control:
// one source of truth for both the planner (`plan_with`, this crate) and the
// composed export (`editroom-render`). The bitrate budget itself is
// `editroom_project::ExportSettings::video_bitrate`; these are the rest of
// the original `ExportSettings` mapping.

/// VideoToolbox's constant-quality value (`-q:v`, 1..100) for a codec and
/// tier. High keeps 65 (the value this exporter has always passed to
/// `h264_videotoolbox`); Web is calibrated so the Web encode lands near the
/// original's 0.085 / 0.2 = 42.5 % tier ratio: on a 720p30 testsrc2 clip
/// q:v 65 gave 4150 kbit/s, q:v 45 1760 kbit/s (H.264, 42 %) and q:v 50
/// 1690 kbit/s (HEVC, 41 %) — see
/// `docs/evidence/p2/wave4-export/quality-calibration.log`.
pub fn videotoolbox_quality(codec: ExportCodec, quality: ExportQuality) -> u32 {
    match (codec, quality) {
        (_, ExportQuality::High) => 65,
        (ExportCodec::H264, ExportQuality::Web) => 45,
        (ExportCodec::Hevc, ExportQuality::Web) => 50,
    }
}

/// AAC bitrate in kbit/s for a quality tier: the original's
/// `AVEncoderBitRateKey` (256 kbit/s High, 160 kbit/s Web).
pub fn aac_bitrate_kbps(quality: ExportQuality) -> u32 {
    match quality {
        ExportQuality::High => 256,
        ExportQuality::Web => 160,
    }
}

/// The keyframe interval in frames: the original's 2 seconds
/// (`AVVideoMaxKeyFrameIntervalKey = Int((fps * 2).rounded())`), at least 1.
pub fn keyframe_interval(fps: f64) -> u64 {
    (fps * 2.0).round().max(1.0) as u64
}

/// VP9 constant-quality value (`-crf`) for a quality tier.
pub fn vp9_crf(quality: ExportQuality) -> u32 {
    match quality {
        ExportQuality::High => 32,
        ExportQuality::Web => 40,
    }
}

/// The HEVC sample entry tag: `hvc1` (what QuickTime and Safari play) in
/// mp4/mov; `None` for other containers (mkv takes no sample entry tag).
pub fn hevc_sample_entry_tag(container: Container) -> Option<&'static str> {
    match container {
        Container::Mp4 | Container::Mov => Some("hvc1"),
        Container::Mkv | Container::Webm => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_size_matches_the_original_shapes() {
        // Sequence 1920x1080: vertical short side is 1080 → 1080x1920.
        let vertical = Reframe {
            shape: Shape::Vertical,
            ..Reframe::default()
        };
        assert_eq!(vertical.render_size(1920, 1080), (1080, 1920));
        // Square: 1080x1080.
        let square = Reframe {
            shape: Shape::Square,
            ..Reframe::default()
        };
        assert_eq!(square.render_size(1920, 1080), (1080, 1080));
        // Portrait 4:5: 1080x1350.
        let portrait = Reframe {
            shape: Shape::Portrait,
            ..Reframe::default()
        };
        assert_eq!(portrait.render_size(1920, 1080), (1080, 1350));
        // An explicit short side scales the tall shape.
        let vertical_small = Reframe {
            shape: Shape::Vertical,
            height: Some(720),
            ..Reframe::default()
        };
        assert_eq!(vertical_small.render_size(1920, 1080), (720, 1280));
        // Original shape with an explicit height keeps the aspect.
        let hd = Reframe {
            height: Some(720),
            ..Reframe::default()
        };
        assert_eq!(hd.render_size(1920, 1080), (1280, 720));
        // Custom aspect with an explicit height: 4:3 at 480 high → 640x480.
        let custom = Reframe {
            shape: Shape::Custom {
                width: 4,
                height: 3,
            },
            height: Some(480),
            ..Reframe::default()
        };
        assert_eq!(custom.render_size(1920, 1080), (640, 480));
        // Custom exact pixel size.
        let exact = Reframe {
            shape: Shape::Custom {
                width: 1000,
                height: 777,
            },
            ..Reframe::default()
        };
        // 777 rounds half away from zero to the even 778, like Swift's rounded().
        assert_eq!(exact.render_size(1920, 1080), (1000, 778));
    }

    #[test]
    fn crops_and_canvas_follow_the_original_reframe_maths() {
        assert!(!Reframe::default().crops(1920, 1080));
        let vertical = Reframe {
            shape: Shape::Vertical,
            ..Reframe::default()
        };
        assert!(vertical.crops(1920, 1080));
        // 16:9 sequence on a 9:16 output: pa=16/9 > oa=9/16, so the canvas
        // is (round(rh·pa), rh) = (3413, 1920) and the output window is
        // centred horizontally.
        let (cw, ch, ox, oy) = vertical.canvas_and_offset(1920, 1080);
        assert_eq!((cw, ch), (3413, 1920));
        assert_eq!(ox, 1167, "centred horizontally");
        assert_eq!(oy, 0);
        // Left anchor keeps the left edge; right anchor the right edge.
        let left = Reframe {
            shape: Shape::Vertical,
            center_x: 0.0,
            ..Reframe::default()
        };
        assert_eq!(left.canvas_and_offset(1920, 1080).2, 0);
        let right = Reframe {
            shape: Shape::Vertical,
            center_x: 1.0,
            ..Reframe::default()
        };
        assert_eq!(right.canvas_and_offset(1920, 1080).2, 3413 - 1080);
        // A tall 9:16 source cropped to square: pa=0.5625 < oa=1 → canvas
        // is (rw, round(rw/pa)) = (1080, 1920), centred vertically.
        let square = Reframe {
            shape: Shape::Square,
            ..Reframe::default()
        };
        let (cw, ch, ox, oy) = square.canvas_and_offset(1080, 1920);
        assert_eq!((cw, ch), (1080, 1920));
        assert_eq!((ox, oy), (0, 420));
        // Out-of-range centres clamp.
        let wild = Reframe {
            shape: Shape::Vertical,
            center_x: 9.0,
            center_y: -9.0,
            ..Reframe::default()
        };
        let (_, _, ox, oy) = wild.canvas_and_offset(1920, 1080);
        assert_eq!(ox, 3413 - 1080);
        assert_eq!(oy, 0);
    }

    #[test]
    fn quality_tier_mapping_is_one_table_for_planner_and_renderer() {
        // Both `plan_with` (this crate) and `editroom-render`'s composed
        // export call these helpers, so the tiers cannot drift apart.
        assert_eq!(
            videotoolbox_quality(ExportCodec::H264, ExportQuality::High),
            65
        );
        assert_eq!(
            videotoolbox_quality(ExportCodec::Hevc, ExportQuality::High),
            65
        );
        assert_eq!(
            videotoolbox_quality(ExportCodec::H264, ExportQuality::Web),
            45
        );
        assert_eq!(
            videotoolbox_quality(ExportCodec::Hevc, ExportQuality::Web),
            50
        );
        assert_eq!(aac_bitrate_kbps(ExportQuality::High), 256);
        assert_eq!(aac_bitrate_kbps(ExportQuality::Web), 160);
        assert_eq!(keyframe_interval(30.0), 60);
        assert_eq!(keyframe_interval(29.97), 60);
        assert_eq!(keyframe_interval(10.0), 20);
        assert_eq!(keyframe_interval(0.0), 1);
        assert_eq!(vp9_crf(ExportQuality::High), 32);
        assert_eq!(vp9_crf(ExportQuality::Web), 40);
        assert_eq!(hevc_sample_entry_tag(Container::Mp4), Some("hvc1"));
        assert_eq!(hevc_sample_entry_tag(Container::Mov), Some("hvc1"));
        assert_eq!(hevc_sample_entry_tag(Container::Mkv), None);
        assert_eq!(hevc_sample_entry_tag(Container::Webm), None);
    }

    #[test]
    fn containers_resolve_from_extension() {
        assert_eq!(
            Container::from_path(Path::new("a.mp4")),
            Some(Container::Mp4)
        );
        assert_eq!(
            Container::from_path(Path::new("a.MOV")),
            Some(Container::Mov)
        );
        assert_eq!(
            Container::from_path(Path::new("a.mkv")),
            Some(Container::Mkv)
        );
        assert_eq!(
            Container::from_path(Path::new("a.webm")),
            Some(Container::Webm)
        );
        assert_eq!(Container::from_path(Path::new("a.wav")), None);
        assert_eq!(Container::default(), Container::Mp4);
        assert_eq!(Container::Webm.extension(), "webm");
        assert_eq!(ExportOptions::default().ceiling_db(), -1.5);
    }
}

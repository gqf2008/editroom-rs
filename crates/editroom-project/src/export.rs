//! Export settings: format, size, loudness target, true-peak ceiling and
//! the output shape / reframe crop, translated from the original
//! `Engine/Exporter.swift` (`ExportSettings`) and `UI/ExportSheet.swift`.
//!
//! These are the shell/renderer's settings rather than part of the project
//! document (the original remembers only the export name and folder on the
//! project); the render plan carries them so the exporter can consume one
//! description.

use serde::{Deserialize, Serialize};

/// What the export writes (original `ExportSettings.Format`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Mp4,
    Wav,
    Fcpxml,
}

/// Encoding quality (original `ExportSettings.Quality`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportQuality {
    #[default]
    High,
    Web,
}

/// Video codec (original `ExportSettings.Codec`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportCodec {
    #[default]
    H264,
    Hevc,
}

/// The output's shape (original `ExportSettings.Shape`): the sequence's own
/// shape, vertical 9:16, square 1:1 or portrait 4:5. Any other shape is
/// expressed by `custom_size`; the picture is cropped around `reframe`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportShape {
    #[default]
    Original,
    Vertical,
    Square,
    Portrait,
}

impl ExportShape {
    pub fn label(self) -> &'static str {
        match self {
            ExportShape::Original => "Sequence shape",
            ExportShape::Vertical => "Vertical 9:16",
            ExportShape::Square => "Square 1:1",
            ExportShape::Portrait => "Portrait 4:5",
        }
    }

    /// Height over width, or `None` for the sequence's own shape
    /// (original `tallness`).
    pub fn tallness(self) -> Option<f64> {
        match self {
            ExportShape::Original => None,
            ExportShape::Vertical => Some(16.0 / 9.0),
            ExportShape::Square => Some(1.0),
            ExportShape::Portrait => Some(5.0 / 4.0),
        }
    }
}

/// A crop rectangle in normalized frame coordinates (0...1 across and down,
/// origin top-left), for custom reframes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedCrop {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The export settings (original `ExportSettings`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExportSettings {
    pub format: ExportFormat,
    /// Output height; `None` keeps the sequence size.
    pub height: Option<u32>,
    pub codec: ExportCodec,
    pub quality: ExportQuality,
    pub include_audio: bool,
    /// Target integrated loudness in LUFS; `None` leaves levels as they are
    /// (original options: −14, −16, −23).
    pub loudness: Option<f64>,
    /// An explicit true-peak ceiling in dBTP for the loudness stage;
    /// `None` uses the format's own (original `Exporter.ceiling`): −1.1 for
    /// WAV, −1.5 for video.
    pub true_peak_db: Option<f64>,
    /// The output's shape; anything but the sequence's own crops the picture.
    pub shape: ExportShape,
    /// Explicit output size for an arbitrary aspect (overrides `shape` and
    /// `height` when set); even dimensions are enforced.
    pub custom_size: Option<(u32, u32)>,
    /// Which part of the picture to keep when cropping, as the crop's centre
    /// (0...1 across and down) (original `reframe`).
    pub reframe: (f64, f64),
    /// An explicit crop rectangle (normalized), for arbitrary crops.
    pub crop: Option<NormalizedCrop>,
    /// Export just the in/out range, when the timeline has one
    /// (original `rangeOnly`).
    pub range_only: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            format: ExportFormat::Mp4,
            height: None,
            codec: ExportCodec::H264,
            quality: ExportQuality::High,
            include_audio: true,
            loudness: None,
            true_peak_db: None,
            shape: ExportShape::Original,
            custom_size: None,
            reframe: (0.5, 0.5),
            crop: None,
            range_only: false,
        }
    }
}

impl ExportSettings {
    /// The loudness targets the export sheet offers
    /// (original `ExportSheet.loudnessTargets`).
    pub const LOUDNESS_TARGETS: [Option<f64>; 4] = [None, Some(-14.0), Some(-16.0), Some(-23.0)];

    /// The bitrate budget for a render size and frame rate
    /// (original `videoBitrate`).
    pub fn video_bitrate(&self, width: u32, height: u32, fps: f64) -> u64 {
        let mut bpp = match self.quality {
            ExportQuality::High => 0.2,
            ExportQuality::Web => 0.085,
        };
        if self.codec == ExportCodec::Hevc {
            bpp *= 0.62;
        }
        (f64::from(width) * f64::from(height) * fps.min(60.0) * bpp) as u64
    }

    /// The output frame size for a sequence of `width` × `height`
    /// (original `renderSize(for:)`), rounding to even dimensions.
    pub fn render_size(&self, width: u32, height: u32) -> (u32, u32) {
        let even = |v: f64| -> u32 { (((v / 2.0).round()) * 2.0).max(2.0) as u32 };
        if let Some((w, h)) = self.custom_size {
            return (even(f64::from(w.max(1))), even(f64::from(h.max(1))));
        }
        if let Some(tall) = self.shape.tallness() {
            let short = f64::from(self.height.unwrap_or_else(|| width.min(height)));
            return (even(short), even(short * tall));
        }
        let h = f64::from(self.height.unwrap_or(height));
        let w = h * f64::from(width) / f64::from(height.max(1));
        (even(w), even(h))
    }

    /// Whether the output crops the sequence's picture
    /// (original `crops(_:)`).
    pub fn crops(&self, width: u32, height: u32) -> bool {
        if self.crop.is_some() {
            return true;
        }
        let (w, h) = self.render_size(width, height);
        let seq_aspect = f64::from(width) / f64::from(height.max(1));
        let out_aspect = f64::from(w) / f64::from(h.max(1));
        (out_aspect - seq_aspect).abs() > 0.01
    }

    /// The true-peak ceiling the loudness stage applies: the explicit
    /// setting when one is given, otherwise the format's own
    /// (original `Exporter.ceiling(_:)`: WAV limits to −1.1 dBTP, video to
    /// −1.5 dBTP).
    pub fn ceiling_db(&self) -> f64 {
        self.true_peak_db.unwrap_or(match self.format {
            ExportFormat::Wav => -1.1,
            ExportFormat::Mp4 | ExportFormat::Fcpxml => -1.5,
        })
    }

    /// The file extension the format writes (original `fileExtension`).
    pub fn file_extension(&self) -> &'static str {
        match self.format {
            ExportFormat::Mp4 => "mp4",
            ExportFormat::Wav => "wav",
            ExportFormat::Fcpxml => "fcpxml",
        }
    }

    /// The crop window in the sequence: the normalized rectangle the output
    /// shows. With an explicit `crop` that rectangle; otherwise the largest
    /// window of the output's aspect that fits around `reframe`.
    pub fn crop_window(&self, width: u32, height: u32) -> NormalizedCrop {
        if let Some(crop) = self.crop {
            return crop;
        }
        let (out_w, out_h) = self.render_size(width, height);
        let out_aspect = f64::from(out_w) / f64::from(out_h.max(1));
        let seq_aspect = f64::from(width) / f64::from(height.max(1));
        let (w, h) = if out_aspect >= seq_aspect {
            (1.0, (seq_aspect / out_aspect).clamp(0.0, 1.0))
        } else {
            ((out_aspect / seq_aspect).clamp(0.0, 1.0), 1.0)
        };
        let cx = self.reframe.0.clamp(w / 2.0, 1.0 - w / 2.0);
        let cy = self.reframe.1.clamp(h / 2.0, 1.0 - h / 2.0);
        NormalizedCrop {
            x: cx - w / 2.0,
            y: cy - h / 2.0,
            width: w,
            height: h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_original_export_sheet() {
        let s = ExportSettings::default();
        assert_eq!(s.format, ExportFormat::Mp4);
        assert!(s.include_audio);
        assert_eq!(s.loudness, None);
        assert_eq!(s.shape, ExportShape::Original);
        assert_eq!(s.reframe, (0.5, 0.5));
        assert_eq!(s.file_extension(), "mp4");
        assert_eq!(s.ceiling_db(), -1.5);
        assert_eq!(
            ExportSettings::LOUDNESS_TARGETS,
            [None, Some(-14.0), Some(-16.0), Some(-23.0)]
        );
    }

    #[test]
    fn render_size_shapes_and_custom_sizes() {
        let mut s = ExportSettings::default();
        assert_eq!(s.render_size(1920, 1080), (1920, 1080));
        s.shape = ExportShape::Vertical;
        assert_eq!(s.render_size(1920, 1080), (1080, 1920));
        s.shape = ExportShape::Square;
        assert_eq!(s.render_size(1920, 1080), (1080, 1080));
        s.shape = ExportShape::Portrait;
        assert_eq!(s.render_size(1920, 1080), (1080, 1350));
        s.shape = ExportShape::Vertical;
        s.height = Some(720);
        assert_eq!(s.render_size(1920, 1080), (720, 1280));
        s.custom_size = Some((1001, 333));
        assert_eq!(s.render_size(1920, 1080), (1002, 334), "even dimensions");
        let parsed: ExportSettings =
            serde_json::from_str(r#"{"loudness":-14,"shape":"square","height":720}"#)
                .expect("settings");
        assert_eq!(parsed.loudness, Some(-14.0));
        assert_eq!(parsed.shape, ExportShape::Square);
        assert_eq!(parsed.height, Some(720));
        assert!(parsed.include_audio, "unspecified fields keep defaults");
    }

    #[test]
    fn crops_and_windows_follow_shape_and_reframe() {
        let mut s = ExportSettings::default();
        assert!(!s.crops(1920, 1080));
        s.shape = ExportShape::Vertical;
        assert!(s.crops(1920, 1080));
        let window = s.crop_window(1920, 1080);
        let width = (1080.0 / 1920.0) / (1920.0 / 1080.0);
        assert!((window.width - width).abs() < 1e-9, "{}", window.width);
        assert!((window.height - 1.0).abs() < 1e-9);
        assert!((window.x - (0.5 - width / 2.0)).abs() < 1e-9);
        s.reframe = (0.0, 0.0);
        let left = s.crop_window(1920, 1080);
        assert_eq!(left.x, 0.0, "the crop stays inside the frame");
        assert_eq!(left.y, 0.0);
        s.crop = Some(NormalizedCrop {
            x: 0.1,
            y: 0.2,
            width: 0.5,
            height: 0.5,
        });
        assert_eq!(s.crop_window(1920, 1080).x, 0.1);
        assert!(s.crops(1920, 1080));
    }

    #[test]
    fn ceiling_follows_format_and_bitrate_quality() {
        let mut s = ExportSettings::default();
        assert_eq!(s.ceiling_db(), -1.5, "video default ceiling");
        assert_eq!(s.true_peak_db, None);
        s.format = ExportFormat::Wav;
        assert_eq!(s.ceiling_db(), -1.1, "WAV's own ceiling is -1.1 dBTP");
        s.format = ExportFormat::Mp4;
        s.true_peak_db = Some(-1.0);
        assert_eq!(s.ceiling_db(), -1.0, "an explicit ceiling wins");
        s.format = ExportFormat::Wav;
        s.true_peak_db = Some(-2.0);
        assert_eq!(s.ceiling_db(), -2.0);
        s.true_peak_db = None;
        assert_eq!(s.ceiling_db(), -1.1, "None returns to the format default");
        let high = ExportSettings::default().video_bitrate(1920, 1080, 30.0);
        let web = ExportSettings {
            quality: ExportQuality::Web,
            ..Default::default()
        }
        .video_bitrate(1920, 1080, 30.0);
        assert!(high > web);
        let hevc = ExportSettings {
            codec: ExportCodec::Hevc,
            ..Default::default()
        }
        .video_bitrate(1920, 1080, 30.0);
        assert!(hevc < high);
    }
}

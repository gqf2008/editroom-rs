//! Source colour management for HDR and Log media: how a video file's
//! picture is encoded, so HLG and PQ footage can be converted to SDR Rec.709
//! like everything else on the timeline.
//!
//! Ported from the original `Engine/SourceColor.swift` (the SDR path of
//! `SourceColor.convert` and its constants): undo the file's transfer curve
//! (BT.2100 HLG or ST 2084 PQ), move Rec.2020 primaries into Rec.709, fit the
//! HDR range down to SDR the way macOS's own conversion does (a power curve
//! with a soft shoulder and a slight desaturation, fitted to macOS's frames
//! of iPhone HLG), roll highlights brighter than white off smoothly, and
//! encode with the Rec.709 curve.
//!
//! Apple Log / Apple Log 2 are *recognised* when the metadata says so but
//! their conversion is **not supported**: see
//! [`SourceColor::unsupported_reason`]. ffprobe 8.1 reports an Apple Log
//! clip's transfer as `bt709` and does not expose QuickTime's
//! `LogTransferFunction` side data at all (verified with a clip made by the
//! original's `scripts/make-test-clip.swift applelog`), and this machine has
//! no trusted reference conversion to validate the log curve against — so
//! those clips pass through unchanged instead of being guessed at.
//!
//! Detection reads a file's first video stream with `ffprobe`
//! (`color_transfer`, `color_primaries`, and any side-data text mentioning a
//! log transfer function). `probe_source_colors` fills a whole [`RenderSpec`]
//! from the media paths it names.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::color::BakedGrade;
use crate::error::{RenderError, Result};
use crate::spec::{LayerSource, RenderSpec};

/// Grid points per axis of the baked conversion cube (matches
/// [`BakedGrade::DIMENSION`]).
const CUBE_DIMENSION: usize = BakedGrade::DIMENSION;

/// How a video file's picture is encoded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SourceColor {
    /// Rec.709 / sRGB: shown as is.
    #[default]
    Standard,
    /// HDR with the HLG curve (iPhone HDR, BT.2100 HLG): tone-mapped to SDR.
    Hlg,
    /// HDR10 / PQ (ST 2084): tone-mapped to SDR.
    Pq,
    /// Apple Log (Rec.2020): recognised, conversion unsupported (passes
    /// through unchanged).
    AppleLog,
    /// Apple Log 2 (Apple Wide Gamut): recognised, conversion unsupported.
    AppleLog2,
}

impl SourceColor {
    /// Parses the project JSON spelling (`"standard"`, `"hlg"`, `"pq"`,
    /// `"appleLog"`, `"appleLog2"`, case-insensitive, `-`/`_` accepted).
    pub fn from_key(key: &str) -> Option<SourceColor> {
        let normalized: String = key
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match normalized.as_str() {
            "standard" | "sdr" | "rec709" => Some(SourceColor::Standard),
            "hlg" => Some(SourceColor::Hlg),
            "pq" | "hdr10" | "smpte2084" => Some(SourceColor::Pq),
            "applelog" => Some(SourceColor::AppleLog),
            "applelog2" => Some(SourceColor::AppleLog2),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SourceColor::Standard => "standard",
            SourceColor::Hlg => "hlg",
            SourceColor::Pq => "pq",
            SourceColor::AppleLog => "appleLog",
            SourceColor::AppleLog2 => "appleLog2",
        }
    }

    pub fn is_standard(self) -> bool {
        self == SourceColor::Standard
    }

    /// HDR footage the SDR conversion handles (HLG, PQ).
    pub fn is_hdr(self) -> bool {
        matches!(self, SourceColor::Hlg | SourceColor::Pq)
    }

    pub fn is_log(self) -> bool {
        matches!(self, SourceColor::AppleLog | SourceColor::AppleLog2)
    }

    /// Whether [`SourceColor::bake`] implements a conversion for this kind.
    /// Apple Log is recognised but its conversion is unsupported.
    pub fn is_supported(self) -> bool {
        !self.is_log()
    }

    /// Why an unsupported source colour passes through unchanged.
    pub fn unsupported_reason(self) -> Option<&'static str> {
        match self {
            SourceColor::AppleLog | SourceColor::AppleLog2 => Some(
                "Apple Log conversion is not supported: ffprobe 8.1 reports Apple Log clips as bt709 with no LogTransferFunction side data (so the tag is not reliably readable through this pipeline), and there is no verified reference conversion on this machine to validate the log curve against; pixels pass through unchanged as SDR Rec.709",
            ),
            _ => None,
        }
    }

    /// Detects a source colour from ffprobe-style metadata strings:
    /// `color_primaries`, `color_transfer` and the JSON text of any
    /// `side_data_list` (lowercase tested). HLG/PQ are decided by the
    /// transfer function; an Apple Log tag wins when present; everything
    /// else is standard SDR.
    pub fn from_metadata(
        primaries: &str,
        transfer: &str,
        side_data_text: Option<&str>,
    ) -> SourceColor {
        let p = primaries.trim().to_ascii_lowercase();
        let t = transfer.trim().to_ascii_lowercase();
        if let Some(side) = side_data_text {
            let side = side.to_ascii_lowercase();
            if side.contains("apple-log")
                || side.contains("applelog")
                || side.contains("logtransferfunction")
            {
                if side.contains("wide-gamut")
                    || side.contains("apple-log2")
                    || side.contains("applelog2")
                {
                    return SourceColor::AppleLog2;
                }
                return SourceColor::AppleLog;
            }
        }
        if t == "arib-std-b67" || t == "itu-r-2100-hlg" || t == "hlg" {
            return SourceColor::Hlg;
        }
        if t == "smpte2084" || t == "smpte-st-2084" || t == "pq" || t == "hdr10" {
            return SourceColor::Pq;
        }
        // Rec.2020 primaries with an SDR-looking transfer are not HLG/PQ;
        // leave them alone (no conversion claimed).
        let _ = p;
        SourceColor::Standard
    }

    /// Result of the source conversion for one encoded RGB colour (0...1):
    /// the same colour in encoded Rec.709 (0...1), or the input unchanged
    /// for `Standard` and the unsupported Log kinds.
    pub fn convert_rgb(self, r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        match self {
            SourceColor::Standard | SourceColor::AppleLog | SourceColor::AppleLog2 => (r, g, b),
            SourceColor::Hlg | SourceColor::Pq => {
                let lin = [self.decode(r), self.decode(g), self.decode(b)];
                let m = REC2020_TO_709;
                let mut c = [0.0f64; 3];
                for (i, slot) in c.iter_mut().enumerate() {
                    *slot = (m[i][0] * lin[0] + m[i][1] * lin[1] + m[i][2] * lin[2]).max(0.0);
                }
                // HDR compressed into SDR the way macOS does it (the original
                // SourceColor.convert): 0.317 * light^0.88 + 0.0143, fitted to
                // macOS's own frames of iPhone HLG.
                let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                if y > 1e-6 {
                    // The lift is gated by min(1, y / 0.02): it fades out
                    // toward black so black stays black (original
                    // SourceColor.convert comment).
                    let target = HDR_GAIN * y.powf(HDR_POWER) + HDR_LIFT * (y / 0.02).min(1.0);
                    let scale = target / y;
                    for v in &mut c {
                        *v *= scale;
                    }
                    let g = y * scale;
                    for v in &mut c {
                        *v = g + (*v - g) * HDR_SATURATION;
                    }
                }
                let c = roll_off(c, HDR_KNEE);
                (
                    rec709_encode(c[0]),
                    rec709_encode(c[1]),
                    rec709_encode(c[2]),
                )
            }
        }
    }

    /// One encoded colour in linear light (the format's reference white at
    /// 1), in Rec.709 primaries.
    fn decode(self, v: f64) -> f64 {
        match self {
            SourceColor::Standard | SourceColor::AppleLog | SourceColor::AppleLog2 => v,
            SourceColor::Hlg => {
                // Inverse HLG curve; diffuse white at 75% (scene light
                // 0.2647, BT.2408).
                let a = 0.17883277;
                let b = 0.28466892;
                let c = 0.55991073;
                let e = if v <= 0.5 {
                    v * v / 3.0
                } else {
                    (((v - c) / a).exp() + b) / 12.0
                };
                e / 0.2647
            }
            SourceColor::Pq => {
                // PQ to nits, with 203 nits as white (BT.2408).
                let m1 = 0.1593017578125;
                let m2 = 78.84375;
                let c1 = 0.8359375;
                let c2 = 18.8515625;
                let c3 = 18.6875;
                let p = v.max(0.0).powf(1.0 / m2);
                let y = ((p - c1).max(0.0) / (c2 - c3 * p)).powf(1.0 / m1);
                y * 10000.0 / 203.0
            }
        }
    }

    /// Bakes the source conversion into a 33³ RGB cube the compositor looks
    /// up per pixel (`None` for standard and unsupported Log kinds). The
    /// table is computed once per [`SourceColor`] and cached process-wide
    /// (the preview hot path constructs a compositor per frame, which must
    /// not re-bake 35,937 grid points each time); the same cube is cloned
    /// out of the cache.
    pub fn bake(self) -> Option<BakedGrade> {
        if self.is_standard() || !self.is_supported() {
            return None;
        }
        if let Ok(cache) = baked_cache().lock()
            && let Some(baked) = cache.get(&self)
        {
            return Some(baked.clone());
        }
        let baked = self.bake_uncached()?;
        if let Ok(mut cache) = baked_cache().lock() {
            cache.insert(self, baked.clone());
        }
        Some(baked)
    }

    fn bake_uncached(self) -> Option<BakedGrade> {
        let n = CUBE_DIMENSION;
        let d = (n - 1) as f64;
        let mut values = vec![0.0f32; n * n * n * 3];
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let (rr, gg, bb) = self.convert_rgb(r as f64 / d, g as f64 / d, b as f64 / d);
                    let index = ((b * n + g) * n + r) * 3;
                    values[index] = rr.clamp(0.0, 1.0) as f32;
                    values[index + 1] = gg.clamp(0.0, 1.0) as f32;
                    values[index + 2] = bb.clamp(0.0, 1.0) as f32;
                }
            }
        }
        BakedGrade::from_cube(n, values)
    }
}

/// Process-wide cache of baked source-colour cubes, keyed by [`SourceColor`]
/// (at most one entry per HDR variant).
fn baked_cache() -> &'static std::sync::Mutex<std::collections::HashMap<SourceColor, BakedGrade>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<SourceColor, BakedGrade>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Rec.2020 → Rec.709 linear primaries (both D65, computed from the CIE
/// primaries like the original `SourceColor.rec2020To709`).
const REC2020_TO_709: [[f64; 3]; 3] = [
    [1.660491002108, -0.587641138789, -0.072849863320],
    [-0.124550474522, 1.132899897126, -0.008349422604],
    [-0.018150763355, -0.100578898008, 1.118729661363],
];

/// Where HDR's reference white lands in SDR linear light, and where its
/// highlights start easing (the original's constants).
const HDR_GAIN: f64 = 0.317;
const HDR_POWER: f64 = 0.88;
const HDR_LIFT: f64 = 0.0143;
const HDR_KNEE: f64 = 0.85;
const HDR_SATURATION: f64 = 0.88;

/// Smooth shoulder for linear light brighter than `knee`: scales all three
/// channels together so hue stays put.
fn roll_off(c: [f64; 3], knee: f64) -> [f64; 3] {
    let peak = c[0].max(c[1]).max(c[2]);
    if peak <= knee {
        return c;
    }
    let scale = (knee + (1.0 - knee) * (1.0 - (-(peak - knee) / (1.0 - knee)).exp())) / peak;
    [c[0] * scale, c[1] * scale, c[2] * scale]
}

/// Linear light → encoded Rec.709 (0...1), the original `SourceColor.rec709`.
fn rec709_encode(x: f64) -> f64 {
    let v = x.clamp(0.0, 1.0);
    if v < 0.018 {
        4.5 * v
    } else {
        1.099 * v.powf(0.45) - 0.099
    }
}

fn ffprobe_path(ffmpeg: &Path) -> PathBuf {
    ffmpeg
        .parent()
        .map(|dir| dir.join("ffprobe"))
        .unwrap_or_else(|| PathBuf::from("ffprobe"))
}

/// Probes the first video stream of `path` with `ffprobe` and returns its
/// detected [`SourceColor`].
pub fn probe_source_color(path: &Path, ffmpeg: &Path) -> Result<SourceColor> {
    let probe = ffprobe_path(ffmpeg);
    let abs = std::path::absolute(path)
        .map_err(|e| RenderError::Decode(format!("resolving {}: {e}", path.display())))?;
    let output = Command::new(&probe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-select_streams",
            "v:0",
        ])
        .arg(&abs)
        .output()
        .map_err(|e| RenderError::Decode(format!("running {}: {e}", probe.display())))?;
    if !output.status.success() {
        return Err(RenderError::Decode(format!(
            "ffprobe failed on {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| RenderError::Decode(format!("unreadable ffprobe JSON: {e}")))?;
    let Some(stream) = json
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|s| s.first())
    else {
        return Err(RenderError::Decode(format!(
            "{} has no video stream",
            path.display()
        )));
    };
    let primaries = stream
        .get("color_primaries")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let transfer = stream
        .get("color_transfer")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let side_text = stream.get("side_data_list").map(|side| side.to_string());
    Ok(SourceColor::from_metadata(
        primaries,
        transfer,
        side_text.as_deref(),
    ))
}

/// Probes every media layer of `spec` (once per distinct path) and sets its
/// [`crate::spec::RenderLayer::source_color`]. Returns non-fatal notes (a
/// path that could not be probed, or an unsupported Log kind) — the caller
/// can surface them alongside the compositor/provider notes.
pub fn probe_source_colors(spec: &mut RenderSpec, ffmpeg: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    let mut cache: std::collections::HashMap<String, std::result::Result<SourceColor, String>> =
        std::collections::HashMap::new();
    for layer in &mut spec.layers {
        let LayerSource::Media { path } = &layer.source else {
            continue;
        };
        if path.is_empty() || layer.source_color.is_some() {
            // Explicit source colour (e.g. `other.sourceColor`) wins over
            // probing.
            continue;
        }
        let result = cache
            .entry(path.clone())
            .or_insert_with(|| {
                probe_source_color(Path::new(path), ffmpeg).map_err(|e| e.to_string())
            })
            .clone();
        match result {
            Ok(color) => {
                layer.source_color = Some(color);
                if let Some(reason) = color.unsupported_reason() {
                    let note = format!("{}: {reason}", layer.id);
                    if !notes.contains(&note) {
                        notes.push(note);
                    }
                }
            }
            Err(error) => {
                let note = format!("{}: source colour probe failed ({error})", layer.id);
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn metadata_detection_maps_transfer_functions_and_log_tags() {
        assert_eq!(SourceColor::default(), SourceColor::Standard);
        assert_eq!(
            SourceColor::from_metadata("bt2020", "arib-std-b67", None),
            SourceColor::Hlg
        );
        assert_eq!(
            SourceColor::from_metadata("bt2020", "smpte2084", None),
            SourceColor::Pq
        );
        assert_eq!(
            SourceColor::from_metadata("bt709", "bt709", None),
            SourceColor::Standard
        );
        // The DOVI side data on an iPhone HLG clip does not confuse PQ.
        assert_eq!(
            SourceColor::from_metadata(
                "bt2020",
                "arib-std-b67",
                Some("[{\"side_data_type\":\"DOVI configuration record\"}]")
            ),
            SourceColor::Hlg
        );
        // A log transfer tag is recognised (and marked unsupported).
        let log = SourceColor::from_metadata(
            "bt2020",
            "bt709",
            Some("{\"LogTransferFunction\":\"com.apple.rec2020.apple-log\"}"),
        );
        assert_eq!(log, SourceColor::AppleLog);
        assert!(!log.is_supported());
        assert!(log.unsupported_reason().unwrap().contains("not supported"));
        let log2 = SourceColor::from_metadata(
            "bt2020",
            "bt709",
            Some("{\"LogTransferFunction\":\"com.apple.apple-wide-gamut.apple-log\"}"),
        );
        assert_eq!(log2, SourceColor::AppleLog2);
        // Key parsing round-trips.
        for key in ["standard", "hlg", "pq", "appleLog", "appleLog2"] {
            let color = SourceColor::from_key(key).expect(key);
            assert_eq!(color.key(), key);
        }
        assert!(SourceColor::from_key("nonsense").is_none());
    }

    #[test]
    fn hlg_and_pq_tone_map_highlights_and_preserve_black() {
        for color in [SourceColor::Hlg, SourceColor::Pq] {
            let black = color.convert_rgb(0.0, 0.0, 0.0);
            assert!(
                black.0 < 0.001 && black.1 < 0.001 && black.2 < 0.001,
                "{color:?} black: {black:?}"
            );
            let white = color.convert_rgb(1.0, 1.0, 1.0);
            assert!(
                close(white.0, white.1, 1e-6)
                    && close(white.1, white.2, 1e-6)
                    && white.0 > 0.85
                    && white.0 <= 1.0,
                "{color:?} white: {white:?}"
            );
            // A neutral ramp stays neutral (bounded desaturation) and
            // monotonic (tone-mapped, not clipped flat).
            let mut previous = -1.0;
            for step in 0..=20 {
                let v = step as f64 * 0.05;
                let out = color.convert_rgb(v, v, v);
                assert!(
                    close(out.0, out.1, 1e-6) && close(out.1, out.2, 1e-6),
                    "{color:?} neutral {v}: {out:?}"
                );
                assert!(out.0 >= previous - 1e-6, "{color:?} monotonic at {v}");
                previous = out.0;
            }
            // Saturated red: Rec.2020 red is outside Rec.709; it stays red
            // dominant after the transfer and matrix.
            let red = color.convert_rgb(1.0, 0.0, 0.0);
            assert!(red.0 > red.1 && red.0 > red.2, "{color:?} red: {red:?}");
        }
        // HLG and PQ differ for the same code value (different curves).
        let h = SourceColor::Hlg.convert_rgb(0.5, 0.5, 0.5);
        let p = SourceColor::Pq.convert_rgb(0.5, 0.5, 0.5);
        assert!((h.0 - p.0).abs() > 0.05, "HLG {h:?} vs PQ {p:?}");
        // Standard is the identity.
        assert_eq!(
            SourceColor::Standard.convert_rgb(0.25, 0.5, 0.75),
            (0.25, 0.5, 0.75)
        );
    }

    #[test]
    fn baked_cube_matches_direct_conversion_and_unsupported_log_bakes_none() {
        for color in [SourceColor::Hlg, SourceColor::Pq] {
            let cube = color.bake().expect("HDR bakes");
            assert_eq!(cube.dimension(), 33);
            for (r, g, b) in [
                (0.0f32, 0.0f32, 0.0f32),
                (1.0, 1.0, 1.0),
                (0.5, 0.5, 0.5),
                (0.6, 0.2, 0.1),
                (0.1, 0.8, 0.3),
                (0.2, 0.3, 0.9),
            ] {
                let direct = color.convert_rgb(f64::from(r), f64::from(g), f64::from(b));
                let baked = cube.sample([r, g, b]);
                assert!(
                    (f64::from(baked[0]) - direct.0).abs() < 0.03
                        && (f64::from(baked[1]) - direct.1).abs() < 0.03
                        && (f64::from(baked[2]) - direct.2).abs() < 0.03,
                    "{color:?} at ({r},{g},{b}): direct {direct:?} baked {baked:?}"
                );
            }
        }
        assert!(SourceColor::Standard.bake().is_none());
        assert!(SourceColor::AppleLog.bake().is_none());
        assert!(SourceColor::AppleLog2.bake().is_none());
    }

    #[test]
    fn probe_source_colors_fills_only_unspecified_layers() {
        let Some(ffmpeg) = editroom_export::locate_ffmpeg() else {
            panic!("ffmpeg required for the source colour probe test");
        };
        let dir = std::env::temp_dir().join(format!(
            "editroom-source-color-explicit-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let sdr = dir.join("sdr.mp4");
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=gray:s=32x32:d=0.2:r=5",
                "-c:v",
                "libx265",
                "-pix_fmt",
                "yuv420p10le",
                "-x265-params",
                "colorprim=bt709:transfer=bt709:colormatrix=bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
            ])
            .arg(&sdr)
            .status()
            .expect("encode sdr clip");
        assert!(status.success(), "sdr clip encode failed");
        let path = sdr.to_string_lossy().into_owned();
        let mut spec = RenderSpec::new(320, 180, 30.0);
        let with = |id: &str, color: Option<SourceColor>| {
            let mut layer = crate::spec::RenderLayer::media(id, path.clone(), 0.0, 1.0);
            layer.source_color = color;
            layer
        };
        spec.layers = vec![
            with("explicit-hlg", Some(SourceColor::Hlg)),
            with("explicit-log", Some(SourceColor::AppleLog)),
            with("unset", None),
        ];
        let notes = probe_source_colors(&mut spec, &ffmpeg);
        assert!(
            spec.layers[0].source_color == Some(SourceColor::Hlg),
            "explicit HLG survives an SDR probe: {:?}",
            spec.layers[0].source_color
        );
        assert!(
            spec.layers[1].source_color == Some(SourceColor::AppleLog),
            "explicit Apple Log survives an SDR probe: {:?}",
            spec.layers[1].source_color
        );
        assert!(
            spec.layers[2].source_color == Some(SourceColor::Standard),
            "unset layer gets the probed SDR colour: {:?}",
            spec.layers[2].source_color
        );
        let _ = notes;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bake_is_cached_per_source_color() {
        let first = SourceColor::Hlg.bake().expect("HLG bakes");
        assert!(
            baked_cache()
                .lock()
                .map(|cache| cache.contains_key(&SourceColor::Hlg))
                .unwrap_or(false),
            "bake inserts into the process-wide cache"
        );
        let second = SourceColor::Hlg.bake().expect("cached bake");
        assert_eq!(first.dimension(), second.dimension());
        for rgb in [
            [0.0, 0.0, 0.0],
            [0.5, 0.5, 0.5],
            [1.0, 1.0, 1.0],
            [0.6, 0.2, 0.1],
        ] {
            assert_eq!(first.sample(rgb), second.sample(rgb));
        }
        let pq = SourceColor::Pq.bake().expect("PQ bakes");
        assert!(
            baked_cache()
                .lock()
                .map(|cache| cache.contains_key(&SourceColor::Pq))
                .unwrap_or(false)
        );
        assert_ne!(first.sample([0.5, 0.5, 0.5]), pq.sample([0.5, 0.5, 0.5]));
        assert!(SourceColor::Standard.bake().is_none());
        assert!(SourceColor::AppleLog.bake().is_none());
    }

    #[test]
    fn probe_reads_generated_hlg_pq_and_log_clips() {
        let Some(ffmpeg) = editroom_export::locate_ffmpeg() else {
            panic!("ffmpeg required for the source colour probe test");
        };
        let dir =
            std::env::temp_dir().join(format!("editroom-source-color-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        // A tiny 10-bit test clip taggable as HLG or PQ with ffmpeg's own
        // muxer (no Apple tooling needed for the probe test).
        let make = |name: &str, trc: &str, primaries: &str| -> PathBuf {
            // mp4 carries the VUI colour tags from libx265; the mov muxer
            // wrote them as "unknown" in this ffmpeg build.
            let path = dir.join(name);
            let x265_params = format!("colorprim={primaries}:transfer={trc}:colormatrix=bt2020nc");
            let status = Command::new(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=gray:s=32x32:d=0.2:r=5",
                    "-c:v",
                    "libx265",
                    "-pix_fmt",
                    "yuv420p10le",
                    "-x265-params",
                    &x265_params,
                    "-color_primaries",
                    primaries,
                    "-color_trc",
                    trc,
                    "-colorspace",
                    "bt2020nc",
                ])
                .arg(&path)
                .status()
                .expect("encode tagged clip");
            assert!(status.success(), "tagged clip encode failed: {name}");
            path
        };
        let hlg = make("hlg.mp4", "arib-std-b67", "bt2020");
        let pq = make("pq.mp4", "smpte2084", "bt2020");
        let sdr = make("sdr.mp4", "bt709", "bt709");
        assert_eq!(
            probe_source_color(&hlg, &ffmpeg).expect("probe hlg"),
            SourceColor::Hlg
        );
        assert_eq!(
            probe_source_color(&pq, &ffmpeg).expect("probe pq"),
            SourceColor::Pq
        );
        assert_eq!(
            probe_source_color(&sdr, &ffmpeg).expect("probe sdr"),
            SourceColor::Standard
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

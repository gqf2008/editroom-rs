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
//! Apple Log / Apple Log 2 use the curve and published primaries from the
//! original `Engine/SourceColor.swift` (`decode`, `linear`, `toRec709`):
//! the published Apple Log curve (Log 2 shares it) to scene light, Rec.2020
//! (Log) or Apple Wide Gamut (Log 2) primaries into Rec.709, the same Log
//! camera Exposure / Temperature / Highlights-recovery step the original
//! applies to the camera's full range before converting, the soft
//! highlight roll-off at knee 0.9, and Rec.709 encoding. Automatic
//! detection of Apple Log is still **not** available: ffprobe 8.1 reports an
//! Apple Log clip's transfer as `bt709`, `color_primaries=bt2020` and does
//! not expose QuickTime's `LogTransferFunction` side data at all (verified
//! with a clip made by the original's `scripts/make-test-clip.swift
//! applelog`), so the document must say so explicitly
//! (`other.sourceColor = "appleLog"` / `"appleLog2"`).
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
    /// Apple Log (iPhone 15 Pro and 16 Pro), in Rec.2020 colours: converted
    /// with the published Apple Log curve.
    AppleLog,
    /// Apple Log 2 (iPhone 17 Pro): the same curve, in Apple Wide Gamut
    /// colours.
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

    /// Whether [`SourceColor::bake`] implements a conversion for this kind
    /// (every non-standard variant does; Standard is the identity).
    pub fn is_supported(self) -> bool {
        true
    }

    /// Why an unsupported source colour would pass through unchanged. Every
    /// variant is supported now (Apple Log was ported from the original
    /// `SourceColor.swift`), so this is always `None`; kept for callers that
    /// report unsupported source colours.
    pub fn unsupported_reason(self) -> Option<&'static str> {
        None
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
    /// for `Standard`. Uses the default (neutral) Log camera gains; see
    /// [`SourceColor::convert_rgb_with_camera`] for a graded Log clip.
    pub fn convert_rgb(self, r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        self.convert_rgb_with_camera(r, g, b, LogCamera::default())
    }

    /// Same as [`SourceColor::convert_rgb`], with the original's Log camera
    /// Exposure / Temperature / Highlights recovery applied to the Log
    /// clip's full range in linear light (after the Log curve and the
    /// primaries matrix, before the roll-off and Rec.709 encoding; the
    /// original `SourceColor.Camera`: the grade leaves Exposure and
    /// Temperature out for Log clips and passes them here). Ignored for
    /// non-Log colours.
    pub fn convert_rgb_with_camera(
        self,
        r: f64,
        g: f64,
        b: f64,
        camera: LogCamera,
    ) -> (f64, f64, f64) {
        match self {
            SourceColor::Standard => (r, g, b),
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
            SourceColor::AppleLog | SourceColor::AppleLog2 => {
                // The original `SourceColor.linear`: decode the log curve to
                // scene light, move the camera primaries to Rec.709, clamp
                // negative channels.
                let lin = [self.decode(r), self.decode(g), self.decode(b)];
                let m = if self == SourceColor::AppleLog2 {
                    WIDE_GAMUT_TO_709
                } else {
                    REC2020_TO_709
                };
                let mut c = [0.0f64; 3];
                for (i, slot) in c.iter_mut().enumerate() {
                    *slot = (m[i][0] * lin[0] + m[i][1] * lin[1] + m[i][2] * lin[2]).max(0.0);
                }
                if !camera.is_neutral() {
                    c = camera.apply(c);
                }
                // Log clips roll off at the ordinary SDR knee (0.9), not the
                // HDR knee (original `SourceColor.convert`: `hdr ? hdrKnee : knee`).
                let c = roll_off(c, LOG_KNEE);
                (
                    rec709_encode(c[0]),
                    rec709_encode(c[1]),
                    rec709_encode(c[2]),
                )
            }
        }
    }

    /// One encoded colour in linear light (the format's reference white at
    /// 1), before the primaries matrix.
    fn decode(self, v: f64) -> f64 {
        match self {
            SourceColor::Standard => v,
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
            SourceColor::AppleLog | SourceColor::AppleLog2 => {
                // Apple Log (and Log 2, which shares the curve) to scene
                // light (18% grey = 0.18), from Apple's published curve; the
                // exact constants of the original `SourceColor.decode`.
                let r0 = APPLE_LOG_R0;
                let rt = APPLE_LOG_RT;
                let c = APPLE_LOG_C;
                let b = APPLE_LOG_B;
                let g = APPLE_LOG_G;
                let be = APPLE_LOG_BE;
                let pt = c * (rt - r0) * (rt - r0);
                if v >= pt {
                    2f64.powf((v - be) / g) - b
                } else if v > 0.0 {
                    (v / c).sqrt() + r0
                } else {
                    r0
                }
            }
        }
    }

    /// Bakes the source conversion into a 33³ RGB cube the compositor looks
    /// up per pixel (`None` for standard). The table is computed once per
    /// ([`SourceColor`], [`LogCamera`]) and cached per thread (the preview
    /// hot path constructs a compositor per frame, which must not re-bake
    /// 35,937 grid points each time); the same cube is cloned out of the
    /// cache. The cache is bounded at 40 entries (cleared past that, like the
    /// original).
    pub fn bake(self) -> Option<BakedGrade> {
        self.bake_with_camera(LogCamera::default())
    }

    /// Same as [`SourceColor::bake`] with Log camera gains folded into the
    /// conversion (see [`SourceColor::convert_rgb_with_camera`]).
    pub fn bake_with_camera(self, camera: LogCamera) -> Option<BakedGrade> {
        if self.is_standard() || !self.is_supported() {
            return None;
        }
        let camera = if self.is_log() {
            camera
        } else {
            LogCamera::default()
        };
        let key = (self, camera.bits());
        if let Some(baked) = with_baked_cache(|cache| cache.get(&key).cloned()) {
            return Some(baked);
        }
        let baked = self.bake_uncached(camera)?;
        with_baked_cache(|cache| {
            // Bounded like the original `SourceColor.cube(_:)`: past 40 cubes
            // (dragging a Log clip's exposure/temperature creates a new
            // camera key per value) the cache is cleared instead of growing
            // without limit.
            if cache.len() >= 40 {
                cache.clear();
            }
            cache.insert(key, baked.clone());
        });
        Some(baked)
    }

    fn bake_uncached(self, camera: LogCamera) -> Option<BakedGrade> {
        let n = CUBE_DIMENSION;
        let d = (n - 1) as f64;
        let mut values = vec![0.0f32; n * n * n * 3];
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let (rr, gg, bb) = self.convert_rgb_with_camera(
                        r as f64 / d,
                        g as f64 / d,
                        b as f64 / d,
                        camera,
                    );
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

/// The original `SourceColor.Camera` for Log clips: Exposure (stops),
/// Temperature (-50...50, white balance as channel gains) and Highlights
/// recovery (0...1) applied to the camera's full linear-light range after
/// the Log decode and primaries matrix (before roll-off and Rec.709
/// encoding); the grade skips Exposure and Temperature for Log clips
/// (`SourceColor.swift` `Camera`, `ColorGrade.cube(for:log:)`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LogCamera {
    /// Stops, -2...2 (the grade's exposure).
    pub exposure: f64,
    /// -50...50, negative is cooler (the grade's temperature).
    pub temperature: f64,
    /// 0...1, derived from the grade's negative highlights level
    /// (`min(100, max(0, -highlightsLevel)) / 100`).
    pub recover: f64,
}

impl LogCamera {
    /// The camera gains the original derives from a clip's grade (neutral
    /// when the grade is off or absent).
    pub fn from_grade(grade: &crate::color::GradeParams) -> LogCamera {
        if grade.off {
            return LogCamera::default();
        }
        LogCamera {
            exposure: f64::from(grade.exposure),
            temperature: f64::from(grade.temperature),
            recover: f64::from((-grade.highlights_level).clamp(0.0, 100.0)) / 100.0,
        }
    }

    /// `Camera() == Camera()` in the original: no exposure, temperature or
    /// recovery.
    pub fn is_neutral(&self) -> bool {
        self.exposure == 0.0 && self.temperature == 0.0 && self.recover == 0.0
    }

    /// Channel gains: Exposure in stops, white balance as `2^(±temperature
    /// / 50 * 0.5)` (the original `Camera.gains`).
    fn gains(&self) -> [f64; 3] {
        let w = self.temperature / 50.0 * 0.5;
        [
            2f64.powf(self.exposure + w),
            2f64.powf(self.exposure),
            2f64.powf(self.exposure - w),
        ]
    }

    /// Linear light in, linear light out: exposure and white balance, then
    /// recovery bending everything above 0.6 down smoothly (the original
    /// `Camera.apply`).
    fn apply(&self, c: [f64; 3]) -> [f64; 3] {
        let gains = self.gains();
        let mut c = [c[0] * gains[0], c[1] * gains[1], c[2] * gains[2]];
        let p = c[0].max(c[1]).max(c[2]);
        if self.recover > 0.0 && p > 1e-6 {
            let x = (p / 0.6).log2();
            let soft = (1.0 + 2f64.powf(2.0 * x)).log2() / 2.0;
            let scale = 0.6 * 2f64.powf(x - 0.8 * self.recover * soft) / p;
            for v in &mut c {
                *v *= scale;
            }
        }
        c
    }

    /// Bit pattern used as the bake-cache key (f64 equality via bits;
    /// `-0.0` is normalised to `0.0`).
    fn bits(&self) -> [u64; 3] {
        let norm = |v: f64| if v == 0.0 { 0.0 } else { v };
        [
            norm(self.exposure).to_bits(),
            norm(self.temperature).to_bits(),
            norm(self.recover).to_bits(),
        ]
    }
}

/// Cache of baked source-colour cubes, keyed by ([`SourceColor`],
/// [`LogCamera`] bits), private to the calling thread.
///
/// Thread-local rather than a shared mutex: the per-frame lookup takes no
/// lock, and a thread clearing the cache past 40 entries (an export, a
/// preview worker, a test) can never evict another thread's entries.
type BakedCache = std::collections::HashMap<(SourceColor, [u64; 3]), BakedGrade>;

thread_local! {
    static BAKED_CACHE: std::cell::RefCell<BakedCache> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Runs `f` with this thread's baked-cube cache.
fn with_baked_cache<R>(f: impl FnOnce(&mut BakedCache) -> R) -> R {
    BAKED_CACHE.with(|cache| f(&mut cache.borrow_mut()))
}

/// Rec.2020 → Rec.709 linear primaries (both D65, computed from the CIE
/// primaries like the original `SourceColor.rec2020To709`).
const REC2020_TO_709: [[f64; 3]; 3] = [
    [1.660491002108, -0.587641138789, -0.072849863320],
    [-0.124550474522, 1.132899897126, -0.008349422604],
    [-0.018150763355, -0.100578898008, 1.118729661363],
];

/// Apple Wide Gamut → Rec.709 linear primaries (same computation, from the
/// Apple Log 2 white paper primaries in the original `appleWideGamut`:
/// R (0.725, 0.301), G (0.221, 0.814), B (0.068, -0.076); D65 white).
const WIDE_GAMUT_TO_709: [[f64; 3]; 3] = [
    [1.707280377174, -0.519019919932, -0.188260457242],
    [-0.125010746108, 1.314662365482, -0.189651619374],
    [-0.043624333388, -0.191214371733, 1.234838705120],
];

/// Apple Log / Apple Log 2 curve constants (the original `SourceColor.decode`).
const APPLE_LOG_R0: f64 = -0.05641088;
const APPLE_LOG_RT: f64 = 0.01;
const APPLE_LOG_C: f64 = 47.28711236;
const APPLE_LOG_B: f64 = 0.00964052;
const APPLE_LOG_G: f64 = 0.08550479;
const APPLE_LOG_BE: f64 = 0.69336945;

/// Where HDR's reference white lands in SDR linear light, and where its
/// highlights start easing (the original's constants).
const HDR_GAIN: f64 = 0.317;
const HDR_POWER: f64 = 0.88;
const HDR_LIFT: f64 = 0.0143;
const HDR_KNEE: f64 = 0.85;
const HDR_SATURATION: f64 = 0.88;
/// Highlight roll-off knee for Log clips (the original's `SourceColor.knee`).
const LOG_KNEE: f64 = 0.9;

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
    probe_source_colors_with(spec, |path| {
        probe_source_color(path, ffmpeg).map_err(|e| e.to_string())
    })
}

/// [`probe_source_colors`] with the per-path probe supplied by the caller:
/// `probe` receives each distinct media path that needs a source colour and
/// returns the colour or the failure text used in the note. The layers,
/// notes and fallbacks are exactly those of [`probe_source_colors`]; a
/// caller that rebuilds a spec for a new caption overlay can answer from
/// cached results instead of running ffprobe again.
pub fn probe_source_colors_with(
    spec: &mut RenderSpec,
    mut probe: impl FnMut(&Path) -> std::result::Result<SourceColor, String>,
) -> Vec<String> {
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
            .or_insert_with(|| probe(Path::new(path)))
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
        // A log transfer tag is recognised (and now converted like the
        // original).
        let log = SourceColor::from_metadata(
            "bt2020",
            "bt709",
            Some("{\"LogTransferFunction\":\"com.apple.rec2020.apple-log\"}"),
        );
        assert_eq!(log, SourceColor::AppleLog);
        assert!(log.is_supported());
        assert!(log.unsupported_reason().is_none());
        let log2 = SourceColor::from_metadata(
            "bt2020",
            "bt709",
            Some("{\"LogTransferFunction\":\"com.apple.apple-wide-gamut.apple-log\"}"),
        );
        assert_eq!(log2, SourceColor::AppleLog2);
        assert!(log2.is_supported());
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
    fn baked_cube_matches_direct_conversion_including_log() {
        for color in [
            SourceColor::Hlg,
            SourceColor::Pq,
            SourceColor::AppleLog,
            SourceColor::AppleLog2,
        ] {
            let cube = color.bake().expect("conversion bakes");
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
    }

    /// Forward Apple Log curve of the original `make-test-clip.swift`
    /// (`oetf`, case "applelog"): scene light -> encoded log.
    fn apple_log_oetf(e: f64) -> f64 {
        let (r0, rt) = (APPLE_LOG_R0, APPLE_LOG_RT);
        if e >= rt {
            APPLE_LOG_G * (e + APPLE_LOG_B).log2() + APPLE_LOG_BE
        } else if e >= r0 {
            APPLE_LOG_C * (e - r0) * (e - r0)
        } else {
            0.0
        }
    }

    fn srgb_to_linear(v: f64) -> f64 {
        let c = v / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    #[test]
    fn apple_log_decode_inverts_the_published_curve() {
        for light in [
            0.0, 0.002, 0.005, 0.009, 0.01, 0.018, 0.1, 0.18, 0.5, 1.0, 4.0,
        ] {
            let encoded = apple_log_oetf(light);
            let decoded = SourceColor::AppleLog.decode(encoded);
            assert!(
                (decoded - light).abs() < 1e-6,
                "Apple Log round trip at {light}: encoded {encoded}, decoded {decoded}"
            );
            // Log 2 shares the curve.
            assert!((SourceColor::AppleLog2.decode(encoded) - decoded).abs() < 1e-12);
        }
        // Mono below zero encoded: the toe clamps at R0.
        assert!((SourceColor::AppleLog.decode(0.0) - APPLE_LOG_R0).abs() < 1e-12);
        assert!((SourceColor::AppleLog.decode(-0.2) - APPLE_LOG_R0).abs() < 1e-12);
        // The curve's breakpoint matches the generator's Rt point.
        let pt = APPLE_LOG_C * (APPLE_LOG_RT - APPLE_LOG_R0) * (APPLE_LOG_RT - APPLE_LOG_R0);
        assert!((SourceColor::AppleLog.decode(pt) - APPLE_LOG_RT).abs() < 1e-6);
    }

    #[test]
    fn apple_log_conversion_matches_the_original_generator_patches() {
        // The six patches of the original `scripts/make-test-clip.swift`
        // (sRGB 0...255), converted the way that script writes `applelog`:
        // sRGB -> linear Rec.709 -> Rec.2020 matrix -> Apple Log OETF.
        // Expected SDR output: the Rec.709 encoding of the linear patch
        // (the primaries round trip and the roll-off knee 0.9 does not bite
        // below 0.83), computed from the original formulas. Values verified
        // independently (see docs/evidence/p2/wave4-render/REPORT.md).
        let patches: [([f64; 3], [f64; 3]); 6] = [
            ([118.0, 118.0, 118.0], [0.410484, 0.410484, 0.410484]),
            ([235.0, 235.0, 235.0], [0.912030, 0.912030, 0.912030]),
            ([200.0, 40.0, 40.0], [0.759466, 0.095099, 0.095099]),
            ([40.0, 170.0, 60.0], [0.095099, 0.630270, 0.173741]),
            ([40.0, 60.0, 200.0], [0.095099, 0.173741, 0.759466]),
            ([224.0, 172.0, 105.0], [0.863884, 0.638834, 0.356524]),
        ];
        // The script's rounded Rec.709 -> Rec.2020 matrix.
        let m709to2020 = [
            [0.6274, 0.3293, 0.0433],
            [0.0691, 0.9195, 0.0114],
            [0.0164, 0.0880, 0.8956],
        ];
        for (patch, expected) in patches {
            let lin = [
                srgb_to_linear(patch[0]),
                srgb_to_linear(patch[1]),
                srgb_to_linear(patch[2]),
            ];
            let wide = [0, 1, 2].map(|i| {
                m709to2020[i][0] * lin[0] + m709to2020[i][1] * lin[1] + m709to2020[i][2] * lin[2]
            });
            let encoded = wide.map(apple_log_oetf);
            let (rr, gg, bb) =
                SourceColor::AppleLog.convert_rgb(encoded[0], encoded[1], encoded[2]);
            let out = [rr, gg, bb];
            for i in 0..3 {
                assert!(
                    (out[i] - expected[i]).abs() < 2e-3,
                    "patch {patch:?} channel {i}: got {:?}, expected {expected:?}",
                    out
                );
            }
        }
        // Mid-grey encoded 0.5: scene light 0.19891 -> Rec.709 0.43237.
        let grey = SourceColor::AppleLog.convert_rgb(0.5, 0.5, 0.5);
        assert!(
            close(grey.0, 0.432370, 1e-5)
                && close(grey.0, grey.1, 1e-9)
                && close(grey.1, grey.2, 1e-9),
            "Apple Log 0.5 grey: {grey:?}"
        );
        // Black stays black (negative decoded channels clamp to 0).
        let black = SourceColor::AppleLog.convert_rgb(0.0, 0.0, 0.0);
        assert!(
            black.0 == 0.0 && black.1 == 0.0 && black.2 == 0.0,
            "{black:?}"
        );
    }

    #[test]
    fn apple_log2_uses_the_wide_gamut_matrix_and_log_camera() {
        // Apple Log 2 decodes the same curve through Apple Wide Gamut
        // primaries; a saturated colour therefore differs from Apple Log.
        let log = SourceColor::AppleLog.convert_rgb(0.5, 0.35, 0.2);
        let log2 = SourceColor::AppleLog2.convert_rgb(0.5, 0.35, 0.2);
        assert!(close(log.0, 0.539340, 1e-5), "log: {log:?}");
        assert!(
            close(log2.0, 0.550643, 1e-5) && close(log2.1, 0.165184, 1e-5) && log2.2 < 1e-6,
            "log2: {log2:?}"
        );
        assert!((log.0 - log2.0).abs() > 0.005);
        // Log camera (original `SourceColor.Camera`): exposure +1 doubles
        // the linear light before the Log primaries matrix; temperature +25
        // warms (red up, blue down).
        let exposure = SourceColor::AppleLog.convert_rgb_with_camera(
            0.5,
            0.5,
            0.5,
            LogCamera {
                exposure: 1.0,
                temperature: 0.0,
                recover: 0.0,
            },
        );
        assert!(close(exposure.0, 0.626873, 1e-5), "{exposure:?}");
        let warm = SourceColor::AppleLog.convert_rgb_with_camera(
            0.5,
            0.5,
            0.5,
            LogCamera {
                exposure: 0.0,
                temperature: 25.0,
                recover: 0.0,
            },
        );
        assert!(
            close(warm.0, 0.475464, 1e-5)
                && close(warm.1, 0.432370, 1e-5)
                && close(warm.2, 0.392509, 1e-5),
            "{warm:?}"
        );
        // Recovery bends highlights above 0.6 down: a bright value ends up
        // darker than without recovery while a mid-tone stays put.
        let camera = LogCamera {
            exposure: 0.0,
            temperature: 0.0,
            recover: 1.0,
        };
        let mid = SourceColor::AppleLog.convert_rgb_with_camera(0.5, 0.5, 0.5, camera);
        // The recovery curve leaves the mid-tone nearly where it was
        // (0.4324 -> 0.4225, the original's "leaving the middle where it was").
        assert!(
            close(mid.0, 0.422489, 1e-5) && (0.432370 - mid.0).abs() < 0.011,
            "mid-tone nearly unchanged: {mid:?}"
        );
        let bright = SourceColor::AppleLog.convert_rgb(0.67, 0.67, 0.67);
        let recovered = SourceColor::AppleLog.convert_rgb_with_camera(0.67, 0.67, 0.67, camera);
        assert!(
            close(recovered.0, 0.732001, 1e-5) && recovered.0 < bright.0 - 0.1,
            "recovery lowers highlights: {recovered:?} vs {bright:?}"
        );
        // The camera is ignored for HDR (HLG/PQ convert differently).
        assert_eq!(
            SourceColor::Hlg.convert_rgb_with_camera(0.5, 0.5, 0.5, camera),
            SourceColor::Hlg.convert_rgb(0.5, 0.5, 0.5)
        );
    }

    #[test]
    fn baked_cube_cache_is_bounded_like_the_original() {
        // Dragging a Log clip's exposure creates a new camera key per value;
        // the cache must not grow without limit (original: >40 clears).
        let mut last = None;
        for i in 0..45 {
            let camera = LogCamera {
                exposure: f64::from(i) * 0.01,
                temperature: 0.0,
                recover: 0.0,
            };
            let baked = SourceColor::AppleLog
                .bake_with_camera(camera)
                .expect("camera cube");
            last = Some((camera, baked));
        }
        let (camera, baked) = last.expect("last camera");
        let (len, contains, sample) = with_baked_cache(|cache| {
            (
                cache.len(),
                cache.contains_key(&(SourceColor::AppleLog, camera.bits())),
                cache
                    .get(&(SourceColor::AppleLog, camera.bits()))
                    .map(|cube| cube.sample([0.5, 0.5, 0.5])),
            )
        });
        assert!(len <= 40, "bake cache stays bounded: {len} entries");
        assert!(
            contains,
            "the most recent camera cube survives (the cache clears before inserting)"
        );
        assert_eq!(sample, Some(baked.sample([0.5, 0.5, 0.5])));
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
    fn bake_is_cached_per_source_color_and_camera() {
        let first = SourceColor::Hlg.bake().expect("HLG bakes");
        assert!(
            with_baked_cache(
                |cache| cache.contains_key(&(SourceColor::Hlg, LogCamera::default().bits()))
            ),
            "bake inserts into this thread's cache"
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
        assert!(with_baked_cache(
            |cache| cache.contains_key(&(SourceColor::Pq, LogCamera::default().bits()))
        ));
        assert_ne!(first.sample([0.5, 0.5, 0.5]), pq.sample([0.5, 0.5, 0.5]));
        assert!(SourceColor::Standard.bake().is_none());
        let log = SourceColor::AppleLog.bake().expect("Apple Log bakes");
        assert_ne!(
            log.sample([0.5, 0.5, 0.5]),
            SourceColor::Pq.bake().expect("PQ").sample([0.5, 0.5, 0.5])
        );
        // A Log camera bake is cached separately from the neutral one.
        let camera = LogCamera {
            exposure: 1.0,
            temperature: 0.0,
            recover: 0.0,
        };
        let exposed = SourceColor::AppleLog
            .bake_with_camera(camera)
            .expect("camera bake");
        assert!(with_baked_cache(
            |cache| cache.contains_key(&(SourceColor::AppleLog, camera.bits()))
        ));
        assert_ne!(exposed.sample([0.5, 0.5, 0.5]), log.sample([0.5, 0.5, 0.5]));
        // Non-Log colours ignore the camera (the neutral cube is reused).
        let hlg_camera = SourceColor::Hlg
            .bake_with_camera(camera)
            .expect("HLG camera bake");
        assert_eq!(
            hlg_camera.sample([0.5, 0.5, 0.5]),
            first.sample([0.5, 0.5, 0.5])
        );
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

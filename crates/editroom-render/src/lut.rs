//! Adobe/Resolve `.cube` LUT files: parsing (1D and 3D), trilinear sampling
//! and frame application with a strength mix.
//!
//! Format facts (as the original `CubeLUT` in `Model/ColorGrade.swift:290–355`
//! handles them, plus the 1D form the task asks for):
//! - `LUT_3D_SIZE n` or `LUT_1D_SIZE n` gives the entry count per axis;
//! - `DOMAIN_MIN r g b` / `DOMAIN_MAX r g b` map the table's input range
//!   (defaults 0 0 0 and 1 1 1);
//! - data lines are three floats; lines may have `#` comments and spaces/tabs
//!   anywhere; other keywords (`TITLE`, `LUT_3D_INPUT_RANGE`, …) are skipped;
//! - 3D tables are ordered with red changing fastest, then green, then blue,
//!   matching `(b * size + g) * size + r`.
//!
//! Size bounds are part of the contract: a `.cube` file is untrusted input.
//! A 3D table is capped at [`MAX_3D_SIZE`] = 128 (128³ × 3 × 4 bytes ≈ 25 MB)
//! and a 1D table at [`MAX_1D_SIZE`] = 65536 (≈ 0.75 MB); both must be at
//! least 2, because a one-point table cannot express a ramp. The original
//! accepts up to 256³ (≈ 200 MB of f32); 128 keeps the worst-case allocation
//! bounded at ~25 MB while covering every practical creative LUT. The whole
//! file is limited to [`MAX_CUBE_BYTES`] = 64 MiB before reading.

use std::fmt;
use std::io::Read;
use std::path::Path;

use crate::frame::Frame;

/// Largest 3D table accepted per axis (memory bound: ~25 MB of f32).
pub const MAX_3D_SIZE: usize = 128;
/// Largest 1D table accepted (memory bound: ~0.75 MB of f32).
pub const MAX_1D_SIZE: usize = 65_536;
/// Largest `.cube` file accepted, in bytes (64 MiB). Untrusted input is
/// rejected before the whole file is read.
pub const MAX_CUBE_BYTES: u64 = 64 * 1024 * 1024;

/// Why a `.cube` file was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LutError {
    Io(String),
    MissingSize,
    BothSizes,
    InvalidSize(String),
    SizeOutOfRange {
        kind: &'static str,
        size: usize,
        max: usize,
    },
    InvalidDomain,
    BadDataLine {
        line: usize,
        text: String,
    },
    WrongEntryCount {
        expected: usize,
        got: usize,
    },
    TooLarge {
        bytes: u64,
        max: u64,
    },
}

impl fmt::Display for LutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LutError::Io(message) => write!(f, "cannot read LUT: {message}"),
            LutError::MissingSize => write!(f, "no LUT_3D_SIZE or LUT_1D_SIZE"),
            LutError::BothSizes => write!(f, "both LUT_3D_SIZE and LUT_1D_SIZE are present"),
            LutError::InvalidSize(text) => write!(f, "invalid LUT size: {text}"),
            LutError::SizeOutOfRange { kind, size, max } => {
                write!(f, "{kind} size {size} is outside 2..={max}")
            }
            LutError::InvalidDomain => {
                write!(f, "DOMAIN_MIN must be below DOMAIN_MAX on every channel")
            }
            LutError::BadDataLine { line, text } => {
                write!(f, "line {line} is not three numbers: {text:?}")
            }
            LutError::WrongEntryCount { expected, got } => {
                write!(f, "expected {expected} entries, found {got}")
            }
            LutError::TooLarge { bytes, max } => {
                write!(f, "LUT file is {bytes} bytes, above the {max}-byte limit")
            }
        }
    }
}

impl std::error::Error for LutError {}

#[derive(Clone, Debug, PartialEq)]
enum LutKind {
    Lut1D { size: usize, values: Vec<f32> },
    Lut3D { size: usize, values: Vec<f32> },
}

/// A parsed `.cube` lookup table.
#[derive(Clone, Debug, PartialEq)]
pub struct CubeLut {
    kind: LutKind,
    title: Option<String>,
    domain_min: [f32; 3],
    domain_max: [f32; 3],
}

impl CubeLut {
    /// Parses `.cube` text.
    pub fn parse(text: &str) -> Result<CubeLut, LutError> {
        let mut size_3d: Option<usize> = None;
        let mut size_1d: Option<usize> = None;
        let mut values: Vec<f32> = Vec::new();
        let mut title: Option<String> = None;
        let mut domain_min = [0.0f32; 3];
        let mut domain_max = [1.0f32; 3];

        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            // UTF-8 BOM on the first line and `#` comments.
            let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
            let line = match raw.find('#') {
                Some(hash) => &raw[..hash],
                None => raw,
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let first = parts.next().unwrap_or_default();
            match first {
                "TITLE" => {
                    title = Some(line["TITLE".len()..].trim().trim_matches('"').to_string());
                }
                "LUT_3D_SIZE" => {
                    let token = parts
                        .next()
                        .ok_or_else(|| LutError::InvalidSize(line.to_string()))?;
                    let size: usize = token
                        .parse()
                        .map_err(|_| LutError::InvalidSize(token.to_string()))?;
                    size_3d = Some(size);
                }
                "LUT_1D_SIZE" => {
                    let token = parts
                        .next()
                        .ok_or_else(|| LutError::InvalidSize(line.to_string()))?;
                    let size: usize = token
                        .parse()
                        .map_err(|_| LutError::InvalidSize(token.to_string()))?;
                    size_1d = Some(size);
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let mut triple = [0.0f32; 3];
                    for slot in &mut triple {
                        let token = parts.next().ok_or_else(|| LutError::BadDataLine {
                            line: line_no,
                            text: line.to_string(),
                        })?;
                        *slot = token
                            .parse::<f32>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .ok_or_else(|| LutError::BadDataLine {
                                line: line_no,
                                text: line.to_string(),
                            })?;
                    }
                    if parts.next().is_some() {
                        return Err(LutError::BadDataLine {
                            line: line_no,
                            text: line.to_string(),
                        });
                    }
                    if first == "DOMAIN_MIN" {
                        domain_min = triple;
                    } else {
                        domain_max = triple;
                    }
                }
                // Other keywords (LUT_3D_INPUT_RANGE, LUT_1D_INPUT_RANGE, …) pass by.
                _ if first
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic()) => {}
                _ => {
                    // A data line is exactly three finite numbers. The original silently
                    // skips malformed lines; a corrupt LUT is better rejected loudly.
                    let mut triple = [0.0f32; 3];
                    triple[0] = parse_number(first).ok_or_else(|| LutError::BadDataLine {
                        line: line_no,
                        text: line.to_string(),
                    })?;
                    for slot in &mut triple[1..] {
                        let token = parts.next().ok_or_else(|| LutError::BadDataLine {
                            line: line_no,
                            text: line.to_string(),
                        })?;
                        *slot = parse_number(token).ok_or_else(|| LutError::BadDataLine {
                            line: line_no,
                            text: line.to_string(),
                        })?;
                    }
                    if parts.next().is_some() {
                        return Err(LutError::BadDataLine {
                            line: line_no,
                            text: line.to_string(),
                        });
                    }
                    values.extend_from_slice(&triple);
                }
            }
        }
        if domain_min
            .iter()
            .zip(domain_max.iter())
            .any(|(lo, hi)| lo >= hi)
        {
            return Err(LutError::InvalidDomain);
        }
        let kind = match (size_3d, size_1d) {
            (Some(_), Some(_)) => return Err(LutError::BothSizes),
            (None, None) => return Err(LutError::MissingSize),
            (Some(size), None) => {
                if !(2..=MAX_3D_SIZE).contains(&size) {
                    return Err(LutError::SizeOutOfRange {
                        kind: "3D",
                        size,
                        max: MAX_3D_SIZE,
                    });
                }
                let expected = size * size * size;
                if values.len() != expected * 3 {
                    return Err(LutError::WrongEntryCount {
                        expected: expected * 3,
                        got: values.len(),
                    });
                }
                LutKind::Lut3D { size, values }
            }
            (None, Some(size)) => {
                if !(2..=MAX_1D_SIZE).contains(&size) {
                    return Err(LutError::SizeOutOfRange {
                        kind: "1D",
                        size,
                        max: MAX_1D_SIZE,
                    });
                }
                let expected = size;
                if values.len() != expected * 3 {
                    return Err(LutError::WrongEntryCount {
                        expected: expected * 3,
                        got: values.len(),
                    });
                }
                LutKind::Lut1D { size, values }
            }
        };
        Ok(CubeLut {
            kind,
            title,
            domain_min,
            domain_max,
        })
    }

    /// Reads and parses a `.cube` file (UTF-8 with Latin-1 tolerated in
    /// comments, as the original does).
    pub fn load(path: &Path) -> Result<CubeLut, LutError> {
        let file = std::fs::File::open(path)
            .map_err(|e| LutError::Io(format!("{}: {e}", path.display())))?;
        if let Ok(meta) = file.metadata()
            && meta.len() > MAX_CUBE_BYTES
        {
            return Err(LutError::TooLarge {
                bytes: meta.len(),
                max: MAX_CUBE_BYTES,
            });
        }
        let mut bytes = Vec::new();
        file.take(MAX_CUBE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| LutError::Io(format!("{}: {e}", path.display())))?;
        if bytes.len() as u64 > MAX_CUBE_BYTES {
            return Err(LutError::TooLarge {
                bytes: bytes.len() as u64,
                max: MAX_CUBE_BYTES,
            });
        }
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        };
        CubeLut::parse(&text)
    }

    /// Entries per axis.
    pub fn size(&self) -> usize {
        match &self.kind {
            LutKind::Lut1D { size, .. } | LutKind::Lut3D { size, .. } => *size,
        }
    }

    /// True for a 1D table.
    pub fn is_1d(&self) -> bool {
        matches!(self.kind, LutKind::Lut1D { .. })
    }

    /// True for a 3D table.
    pub fn is_3d(&self) -> bool {
        matches!(self.kind, LutKind::Lut3D { .. })
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn domain_min(&self) -> [f32; 3] {
        self.domain_min
    }

    pub fn domain_max(&self) -> [f32; 3] {
        self.domain_max
    }

    /// Maps one RGB triple (encoded values) through the table. Inputs outside
    /// `[DOMAIN_MIN, DOMAIN_MAX]` are clamped to the domain.
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let t = [
            normalize(rgb[0], self.domain_min[0], self.domain_max[0]),
            normalize(rgb[1], self.domain_min[1], self.domain_max[1]),
            normalize(rgb[2], self.domain_min[2], self.domain_max[2]),
        ];
        match &self.kind {
            LutKind::Lut3D { size, values } => sample_3d(values, *size, t),
            LutKind::Lut1D { size, values } => sample_1d(values, *size, t),
        }
    }

    /// Applies the LUT to every pixel of `frame` in place, mixing with
    /// `strength` (0 = unchanged, 1 = full LUT). Alpha is untouched.
    pub fn apply_frame(&self, frame: &mut Frame, strength: f32) {
        let k = strength.clamp(0.0, 1.0);
        if k <= 0.0 {
            return;
        }
        for chunk in frame.data.as_chunks_mut::<4>().0 {
            let b = f32::from(chunk[0]) / 255.0;
            let g = f32::from(chunk[1]) / 255.0;
            let r = f32::from(chunk[2]) / 255.0;
            let out = self.sample([r, g, b]);
            chunk[2] = mix_byte(r, out[0], k);
            chunk[1] = mix_byte(g, out[1], k);
            chunk[0] = mix_byte(b, out[2], k);
        }
    }
}

fn parse_number(token: &str) -> Option<f32> {
    token.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn mix_byte(original: f32, mapped: f32, k: f32) -> u8 {
    let mixed = original + (mapped - original) * k;
    (mixed.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn normalize(value: f32, min: f32, max: f32) -> f32 {
    ((value - min) / (max - min)).clamp(0.0, 1.0)
}

fn sample_3d(values: &[f32], size: usize, t: [f32; 3]) -> [f32; 3] {
    let n = size - 1;
    let split = |v: f32| -> (usize, usize, f32) {
        let p = v.clamp(0.0, 1.0) * n as f32;
        let i = (p.floor() as usize).min(size - 2);
        (i, i + 1, p - i as f32)
    };
    let (r0, r1, fr) = split(t[0]);
    let (g0, g1, fg) = split(t[1]);
    let (b0, b1, fb) = split(t[2]);
    let at = |r: usize, g: usize, b: usize, c: usize| -> f32 {
        values[((b * size + g) * size + r) * 3 + c]
    };
    let mut out = [0.0f32; 3];
    for (c, slot) in out.iter_mut().enumerate() {
        let c00 = at(r0, g0, b0, c) * (1.0 - fr) + at(r1, g0, b0, c) * fr;
        let c10 = at(r0, g1, b0, c) * (1.0 - fr) + at(r1, g1, b0, c) * fr;
        let c01 = at(r0, g0, b1, c) * (1.0 - fr) + at(r1, g0, b1, c) * fr;
        let c11 = at(r0, g1, b1, c) * (1.0 - fr) + at(r1, g1, b1, c) * fr;
        *slot = (c00 * (1.0 - fg) + c10 * fg) * (1.0 - fb) + (c01 * (1.0 - fg) + c11 * fg) * fb;
    }
    out
}

fn sample_1d(values: &[f32], size: usize, t: [f32; 3]) -> [f32; 3] {
    let n = size - 1;
    let mut out = [0.0f32; 3];
    for (c, slot) in out.iter_mut().enumerate() {
        let p = t[c].clamp(0.0, 1.0) * n as f32;
        let i = (p.floor() as usize).min(size - 2);
        let f = p - i as f32;
        // A channel's own entry: [entry i] red, green, blue.
        *slot = values[i * 3 + c] * (1.0 - f) + values[(i + 1) * 3 + c] * f;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Rgba;

    fn identity_3d(n: usize) -> String {
        let mut text = format!("TITLE \"identity {n}\"\nLUT_3D_SIZE {n}\n");
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let d = (n - 1) as f32;
                    text.push_str(&format!(
                        "{} {} {}\n",
                        r as f32 / d,
                        g as f32 / d,
                        b as f32 / d
                    ));
                }
            }
        }
        text
    }

    fn identity_1d(n: usize) -> String {
        let mut text = format!("LUT_1D_SIZE {n}\n");
        for i in 0..n {
            let v = i as f32 / (n - 1) as f32;
            text.push_str(&format!("{v} {v} {v}\n"));
        }
        text
    }

    #[test]
    fn identity_3d_returns_input_at_arbitrary_points() {
        let lut = CubeLut::parse(&identity_3d(5)).expect("valid 3D identity");
        assert!(lut.is_3d());
        assert_eq!(lut.size(), 5);
        let out = lut.sample([0.25, 0.5, 0.75]);
        assert!((out[0] - 0.25).abs() < 1e-5);
        assert!((out[1] - 0.5).abs() < 1e-5);
        assert!((out[2] - 0.75).abs() < 1e-5);
        // Exact grid points on a bigger table too.
        let lut = CubeLut::parse(&identity_3d(9)).expect("valid 3D identity");
        for (r, g, b) in [(0.0, 0.0, 0.0), (1.0, 0.0, 0.5), (0.125, 0.375, 0.875)] {
            let out = lut.sample([r, g, b]);
            assert!(
                (out[0] - r).abs() < 1e-5 && (out[1] - g).abs() < 1e-5 && (out[2] - b).abs() < 1e-5
            );
        }
    }

    #[test]
    fn known_3d_transform_swaps_channels() {
        // Swap red and blue at every grid point.
        // Enumerate (b, g, r) with red fastest; output = (b, g, r).
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{b} {g} {r}\n"));
                }
            }
        }
        let lut = CubeLut::parse(&text).expect("channel-swap LUT");
        let out = lut.sample([0.2, 0.4, 0.9]);
        assert!((out[0] - 0.9).abs() < 1e-5, "red out is blue in: {out:?}");
        assert!((out[1] - 0.4).abs() < 1e-5);
        assert!((out[2] - 0.2).abs() < 1e-5);
    }

    #[test]
    fn domain_min_max_maps_the_input_range() {
        // 2-point identity over [0, 10]: input 5 is the midpoint → 0.5 output.
        let text = "LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 10 10 10\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let lut = CubeLut::parse(text).expect("domain LUT");
        assert_eq!(lut.domain_max(), [10.0, 10.0, 10.0]);
        let out = lut.sample([5.0, 5.0, 5.0]);
        assert!((out[0] - 0.5).abs() < 1e-5 && (out[2] - 0.5).abs() < 1e-5);
        // Clamped outside the domain: 50 is past DOMAIN_MAX → full output.
        let high = lut.sample([50.0, 50.0, 50.0]);
        assert!((high[1] - 1.0).abs() < 1e-5, "clamped high: {high:?}");
    }

    #[test]
    fn comments_keywords_and_tabs_are_accepted() {
        let text = "# comment\nTITLE \"tabs\" # trailing\n\nLUT_3D_SIZE\t2\nLUT_3D_INPUT_RANGE 0 1\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n# end\n";
        let lut = CubeLut::parse(text).expect("tabs and comments");
        assert_eq!(lut.title(), Some("tabs"));
        assert_eq!(lut.size(), 2);
    }

    #[test]
    fn identity_1d_and_known_1d_transform() {
        let lut = CubeLut::parse(&identity_1d(17)).expect("1D identity");
        assert!(lut.is_1d());
        let out = lut.sample([0.1, 0.5, 0.9]);
        assert!((out[0] - 0.1).abs() < 1e-4 && (out[2] - 0.9).abs() < 1e-4);
        // Invert each channel.
        let text = String::from("LUT_1D_SIZE 2\n1 1 1\n0 0 0\n");
        let lut = CubeLut::parse(&text).expect("inverting 1D");
        let out = lut.sample([0.25, 0.5, 0.75]);
        assert!(
            (out[0] - 0.75).abs() < 1e-5
                && (out[1] - 0.5).abs() < 1e-5
                && (out[2] - 0.25).abs() < 1e-5
        );
    }

    #[test]
    fn errors_are_reported_for_bad_input() {
        assert_eq!(CubeLut::parse(""), Err(LutError::MissingSize));
        assert_eq!(
            CubeLut::parse("LUT_3D_SIZE 2\n0 0 0\n"),
            Err(LutError::WrongEntryCount {
                expected: 24,
                got: 3
            })
        );
        assert!(matches!(
            CubeLut::parse("LUT_3D_SIZE 1\n0 0 0\n"),
            Err(LutError::SizeOutOfRange {
                kind: "3D",
                size: 1,
                ..
            })
        ));
        assert!(matches!(
            CubeLut::parse("LUT_3D_SIZE 129\n"),
            Err(LutError::SizeOutOfRange {
                kind: "3D",
                size: 129,
                ..
            })
        ));
        assert!(matches!(
            CubeLut::parse("LUT_1D_SIZE 70000\n"),
            Err(LutError::SizeOutOfRange {
                kind: "1D",
                size: 70000,
                ..
            })
        ));
        assert!(matches!(
            CubeLut::parse("LUT_3D_SIZE 2\nLUT_1D_SIZE 2\n"),
            Err(LutError::BothSizes)
        ));
        assert!(matches!(
            CubeLut::parse("LUT_3D_SIZE 2\n1 2 x\n"),
            Err(LutError::BadDataLine { .. })
        ));
        assert!(matches!(
            CubeLut::parse("LUT_3D_SIZE 2\n1 2 3 4\n"),
            Err(LutError::BadDataLine { .. })
        ));
        assert_eq!(
            CubeLut::parse("LUT_3D_SIZE 2\nDOMAIN_MIN 1 1 1\nDOMAIN_MAX 0 0 0\n"),
            Err(LutError::InvalidDomain)
        );
        assert!(matches!(
            CubeLut::parse("LUT_3D_SIZE two\n"),
            Err(LutError::InvalidSize(_))
        ));
    }

    #[test]
    fn apply_frame_mixes_identity_and_known_transform_with_strength() {
        let mut frame = Frame::filled(2, 1, Rgba::new(0.2, 0.5, 0.8, 1.0));
        // 2-point channel swap: (r,g,b) -> (b,g,r).
        let text = "LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n";
        let lut = CubeLut::parse(text).expect("swap LUT");
        lut.apply_frame(&mut frame, 0.5);
        let p = frame.get(0, 0);
        // r = 0.2 + (0.8-0.2)*0.5 = 0.5; b = 0.8 + (0.2-0.8)*0.5 = 0.5; g unchanged.
        assert!((p.r - 0.5).abs() < 0.01, "mixed red: {p:?}");
        assert!((p.b - 0.5).abs() < 0.01, "mixed blue: {p:?}");
        assert!((p.g - 0.5).abs() < 0.01);
        assert!((p.a - 1.0).abs() < 1e-6);
        // strength 0 leaves the frame untouched.
        let mut same = Frame::filled(1, 1, Rgba::new(0.3, 0.4, 0.5, 1.0));
        let before = same.clone();
        lut.apply_frame(&mut same, 0.0);
        assert_eq!(same, before);
    }

    #[test]
    fn load_rejects_files_above_the_64_mib_limit() {
        let dir =
            std::env::temp_dir().join(format!("editroom-render-lut-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let big = dir.join("big.cube");
        // Sparse file: set_len does not allocate the blocks, metadata reports
        // the size and load() rejects it before reading.
        let file = std::fs::File::create(&big).expect("create sparse file");
        file.set_len(MAX_CUBE_BYTES + 1).expect("set len");
        drop(file);
        assert_eq!(
            CubeLut::load(&big),
            Err(LutError::TooLarge {
                bytes: MAX_CUBE_BYTES + 1,
                max: MAX_CUBE_BYTES
            })
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rejects_missing_file() {
        assert!(matches!(
            CubeLut::load(Path::new("/nonexistent/editroom-test.cube")),
            Err(LutError::Io(_))
        ));
    }
}

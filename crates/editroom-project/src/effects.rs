//! Clip look-and-sound parameters translated from the original
//! `Model/Project.swift` (fade curves, transform, blend, mask, chroma key,
//! hue/saturation, levels, grain, voice isolation), `Model/ZoomMove.swift`
//! and `Model/Equalizer.swift`.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::text::TextShadow;

/// How a fade's progress (0 = silent/transparent, 1 = full) is shaped
/// (original `FadeCurve`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FadeCurve {
    #[default]
    Linear,
    /// Exponential (slow start).
    EaseIn,
    /// Logarithmic (fast start).
    EaseOut,
    /// S-curve.
    Smooth,
}

impl FadeCurve {
    /// The name the inspector shows (original `FadeCurve.label`).
    pub fn label(self) -> &'static str {
        match self {
            FadeCurve::Linear => "Linear",
            FadeCurve::EaseIn => "Exponential",
            FadeCurve::EaseOut => "Logarithmic",
            FadeCurve::Smooth => "S-Curve",
        }
    }

    /// Maps fade progress through the curve (original `FadeCurve.apply`).
    pub fn apply(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            FadeCurve::Linear => x,
            FadeCurve::EaseIn => x * x * x,
            FadeCurve::EaseOut => 1.0 - (1.0 - x).powi(3),
            FadeCurve::Smooth => x * x * (3.0 - 2.0 * x),
        }
    }
}

/// Which direction a zoom or move travels (original `ZoomMove.Mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoomMode {
    /// From the full frame to the zoomed framing.
    #[serde(rename = "in")]
    ZoomIn,
    /// In, hold, and back out.
    #[serde(rename = "inOut")]
    InOut,
    /// From the zoomed framing back to the full frame.
    #[serde(rename = "out")]
    ZoomOut,
}

/// A zoom over a clip, set on its Scale (original `ZoomMove`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoomMove {
    pub mode: ZoomMode,
    /// Optional starting scale (nil = 1.0, the full frame).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    #[serde(default)]
    pub p1: f64,
    #[serde(default)]
    pub p2: f64,
    #[serde(default)]
    pub p3: f64,
    #[serde(default)]
    pub p4: f64,
    #[serde(default = "default_true")]
    pub smooth: bool,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_true() -> bool {
    true
}

impl ZoomMove {
    /// Starting scale of the zoom (1.0 when `from` is nil).
    pub fn start_scale(&self) -> f64 {
        self.from.unwrap_or(1.0)
    }

    /// A starting zoom for a clip `length` seconds long (original `starter`).
    pub fn starter(mode: ZoomMode, length: f64) -> ZoomMove {
        let m = (length * 0.25).clamp(0.5, 2.0).min(length / 2.0);
        let (p1, p2, p3, p4) = match mode {
            ZoomMode::ZoomIn => (0.0, m, length, length),
            ZoomMode::ZoomOut => (0.0, 0.0, length - m, length),
            ZoomMode::InOut => (0.0, m, length - m, length),
        };
        ZoomMove {
            mode,
            from: None,
            p1,
            p2,
            p3,
            p4,
            smooth: true,
            other: BTreeMap::new(),
        }
    }

    /// How far in at `u` seconds into the clip: 0 is the full frame, 1 the
    /// clip's Scale (original `amount(at:)`).
    pub fn amount(&self, u: f64) -> f64 {
        match self.mode {
            ZoomMode::ZoomIn => self.ramp(u, self.p1, self.p2),
            ZoomMode::ZoomOut => 1.0 - self.ramp(u, self.p3, self.p4),
            ZoomMode::InOut => {
                if u < self.p3 {
                    self.ramp(u, self.p1, self.p2)
                } else {
                    1.0 - self.ramp(u, self.p3, self.p4)
                }
            }
        }
    }

    fn ramp(&self, u: f64, a: f64, b: f64) -> f64 {
        if b - a <= 1e-6 {
            return if u >= a { 1.0 } else { 0.0 };
        }
        let k = ((u - a) / (b - a)).clamp(0.0, 1.0);
        if self.smooth {
            k * k * (3.0 - 2.0 * k)
        } else {
            k
        }
    }

    /// Where it's all the way in (original `zoomedTime`).
    pub fn zoomed_time(&self, length: f64) -> f64 {
        let last = (length - 1e-3).max(0.0);
        match self.mode {
            ZoomMode::ZoomIn | ZoomMode::InOut => self.p2.clamp(0.0, last),
            ZoomMode::ZoomOut => (self.p3 - 1e-3).clamp(0.0, last),
        }
    }

    /// Kept within a clip `length` long and in order (original `fit`).
    pub fn fit(&mut self, length: f64) {
        let c = |v: f64| v.clamp(0.0, length);
        self.p1 = c(self.p1);
        self.p2 = self.p1.max(c(self.p2));
        self.p3 = self.p2.max(c(self.p3));
        self.p4 = self.p3.max(c(self.p4));
    }

    /// After the clip's start moves later by `d` seconds (original `shift`).
    pub fn shift(&mut self, d: f64, length: f64) {
        self.p1 -= d;
        self.p2 -= d;
        self.p3 -= d;
        self.p4 -= d;
        self.fit(length);
    }

    /// The same move on a clip of another length (original `scaled`).
    pub fn scaled(&self, from: f64, to: f64) -> ZoomMove {
        if from <= 0.0 || (from - to).abs() <= 1e-9 {
            return self.clone();
        }
        let k = to / from;
        let mut m = self.clone();
        m.p1 *= k;
        m.p2 *= k;
        m.p3 *= k;
        m.p4 *= k;
        m.fit(to);
        m
    }
}

/// An animated move on X or Y over a clip, sharing `ZoomMove`'s curve
/// (original `AxisMove`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxisMove {
    pub mode: ZoomMode,
    /// Starting offset in normalized frame coordinates.
    #[serde(default)]
    pub from: f64,
    #[serde(default)]
    pub p1: f64,
    #[serde(default)]
    pub p2: f64,
    #[serde(default)]
    pub p3: f64,
    #[serde(default)]
    pub p4: f64,
    #[serde(default = "default_true")]
    pub smooth: bool,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl AxisMove {
    pub fn starter(mode: ZoomMode, from: f64, length: f64) -> AxisMove {
        let z = ZoomMove::starter(mode, length);
        AxisMove {
            mode,
            from,
            p1: z.p1,
            p2: z.p2,
            p3: z.p3,
            p4: z.p4,
            smooth: z.smooth,
            other: BTreeMap::new(),
        }
    }

    fn as_zoom(&self) -> ZoomMove {
        ZoomMove {
            mode: self.mode,
            from: None,
            p1: self.p1,
            p2: self.p2,
            p3: self.p3,
            p4: self.p4,
            smooth: self.smooth,
            other: BTreeMap::new(),
        }
    }

    /// Progress 0...1 at `u` seconds into the clip: 0 is `from`, 1 the
    /// clip's `x` or `y` (original `amount(at:)`).
    pub fn amount(&self, u: f64) -> f64 {
        self.as_zoom().amount(u)
    }

    /// Where the move is all the way at its target (original `targetTime`).
    pub fn target_time(&self, length: f64) -> f64 {
        self.as_zoom().zoomed_time(length)
    }

    /// Where the move is at its starting offset (original `startTime`).
    pub fn start_time(&self, length: f64) -> f64 {
        let last = (length - 1e-3).max(0.0);
        match self.mode {
            ZoomMode::ZoomIn | ZoomMode::InOut => self.p1.clamp(0.0, last),
            ZoomMode::ZoomOut => self.p4.clamp(0.0, last),
        }
    }

    pub fn fit(&mut self, length: f64) {
        let c = |v: f64| v.clamp(0.0, length);
        self.p1 = c(self.p1);
        self.p2 = self.p1.max(c(self.p2));
        self.p3 = self.p2.max(c(self.p3));
        self.p4 = self.p3.max(c(self.p4));
    }

    pub fn shift(&mut self, d: f64, length: f64) {
        self.p1 -= d;
        self.p2 -= d;
        self.p3 -= d;
        self.p4 -= d;
        self.fit(length);
    }

    pub fn scaled(&self, from: f64, to: f64) -> AxisMove {
        if from <= 0.0 || (from - to).abs() <= 1e-9 {
            return self.clone();
        }
        let k = to / from;
        let mut m = self.clone();
        m.p1 *= k;
        m.p2 *= k;
        m.p3 *= k;
        m.p4 *= k;
        m.fit(to);
        m
    }
}

/// Scale and position of a clip within the frame (original `ClipTransform`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipTransform {
    /// 1 is fitted to the frame.
    #[serde(default = "default_scale")]
    pub scale: f64,
    /// Offset of the clip's centre from the frame's centre, as a fraction of
    /// the frame's width and height. Positive y is down.
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<ZoomMove>,
    #[serde(rename = "xMove", default, skip_serializing_if = "Option::is_none")]
    pub x_move: Option<AxisMove>,
    #[serde(rename = "yMove", default, skip_serializing_if = "Option::is_none")]
    pub y_move: Option<AxisMove>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_scale() -> f64 {
    1.0
}

impl Default for ClipTransform {
    fn default() -> Self {
        ClipTransform {
            scale: 1.0,
            x: 0.0,
            y: 0.0,
            zoom: None,
            x_move: None,
            y_move: None,
            other: BTreeMap::new(),
        }
    }
}

impl ClipTransform {
    /// Scale range a transform may use (`ClipTransform.scaleRange`).
    pub const SCALE_RANGE: (f64, f64) = (0.05, 10.0);

    pub fn is_identity(&self) -> bool {
        self.scale == 1.0
            && self.x == 0.0
            && self.y == 0.0
            && self.zoom.is_none()
            && self.x_move.is_none()
            && self.y_move.is_none()
    }

    /// The framing at `u` seconds into the clip, with any zoom or X/Y move
    /// applied; `None` when that's the plain full frame (original `at(_:)`).
    pub fn at(&self, u: f64) -> Option<ClipTransform> {
        if self.zoom.is_none() && self.x_move.is_none() && self.y_move.is_none() {
            let (x, y) = self.zoomed_offset();
            let mut t = self.clone();
            t.x = x;
            t.y = y;
            return if t.is_identity() { None } else { Some(t) };
        }
        let kz = self.zoom.as_ref().map_or(1.0, |z| z.amount(u));
        let start_scale = self.zoom.as_ref().map_or(1.0, ZoomMove::start_scale);
        let scale = if self.zoom.is_some() {
            start_scale + (self.scale - start_scale) * kz
        } else {
            self.scale
        };
        let (ox, oy) = self.zoomed_offset();
        let offset_factor = match &self.zoom {
            None => 1.0,
            Some(_) if start_scale > 1.001 && self.scale > 1.001 => {
                (scale - 1.0) / (self.scale - 1.0)
            }
            Some(_) => kz,
        };
        let raw_x = match &self.x_move {
            Some(xm) => xm.from + (ox - xm.from) * xm.amount(u),
            None => ox * offset_factor,
        };
        let raw_y = match &self.y_move {
            Some(ym) => ym.from + (oy - ym.from) * ym.amount(u),
            None => oy * offset_factor,
        };
        let mut t = ClipTransform {
            scale,
            x: raw_x,
            y: raw_y,
            zoom: None,
            x_move: None,
            y_move: None,
            other: BTreeMap::new(),
        };
        if t.fills() {
            let m = (t.scale - 1.0) / 2.0;
            t.x = t.x.clamp(-m, m);
            t.y = t.y.clamp(-m, m);
        }
        if t.is_identity() { None } else { Some(t) }
    }

    /// Bigger than the frame: placed by where it frames, never past its edges.
    pub fn fills(&self) -> bool {
        self.scale > 1.001
    }

    /// Maximum allowed offset on X/Y for the current scale (original `axisReach`).
    pub fn axis_reach(&self) -> f64 {
        if self.fills() {
            ((self.scale - 1.0) / 2.0).max(0.0)
        } else {
            (1.0 + self.scale) / 2.0
        }
    }

    pub fn clamped_axis(&self, v: f64) -> f64 {
        if !self.fills() {
            return v;
        }
        let m = (self.scale - 1.0) / 2.0;
        v.clamp(-m, m)
    }

    /// The offset when all the way in, kept covering the frame.
    pub fn zoomed_offset(&self) -> (f64, f64) {
        if !self.fills() {
            return (self.x, self.y);
        }
        let m = (self.scale - 1.0) / 2.0;
        (self.x.clamp(-m, m), self.y.clamp(-m, m))
    }

    pub fn clamp_offsets(&mut self) {
        if !self.fills() {
            return;
        }
        let (x, y) = self.zoomed_offset();
        self.x = x;
        self.y = y;
        let m = (self.scale - 1.0) / 2.0;
        if let Some(xm) = &mut self.x_move {
            xm.from = xm.from.clamp(-m, m);
        }
        if let Some(ym) = &mut self.y_move {
            ym.from = ym.from.clamp(-m, m);
        }
    }
}

/// Photoshop's (and Premiere's) blend modes (original `BlendMode`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    Lighten,
    Screen,
    ColorDodge,
    Add,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub fn label(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Darken => "Darken",
            BlendMode::Multiply => "Multiply",
            BlendMode::ColorBurn => "Color Burn",
            BlendMode::LinearBurn => "Linear Burn",
            BlendMode::Lighten => "Lighten",
            BlendMode::Screen => "Screen",
            BlendMode::ColorDodge => "Color Dodge",
            BlendMode::Add => "Add",
            BlendMode::Overlay => "Overlay",
            BlendMode::SoftLight => "Soft Light",
            BlendMode::HardLight => "Hard Light",
            BlendMode::Difference => "Difference",
            BlendMode::Exclusion => "Exclusion",
            BlendMode::Hue => "Hue",
            BlendMode::Saturation => "Saturation",
            BlendMode::Color => "Color",
            BlendMode::Luminosity => "Luminosity",
        }
    }

    /// The snake_case name agents use (`color_burn`, `soft_light`, …).
    pub fn key(self) -> String {
        let mut out = String::new();
        for c in self.label().chars() {
            if c == ' ' {
                out.push('_');
            } else if c.is_uppercase() && !out.is_empty() && !out.ends_with('_') {
                out.push('_');
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_lowercase());
            }
        }
        out
    }

    /// Parses a snake_case key back to a mode.
    pub fn from_key(key: &str) -> Option<BlendMode> {
        let wanted = key.trim().to_lowercase().replace(' ', "_");
        const ALL: [BlendMode; 18] = [
            BlendMode::Normal,
            BlendMode::Darken,
            BlendMode::Multiply,
            BlendMode::ColorBurn,
            BlendMode::LinearBurn,
            BlendMode::Lighten,
            BlendMode::Screen,
            BlendMode::ColorDodge,
            BlendMode::Add,
            BlendMode::Overlay,
            BlendMode::SoftLight,
            BlendMode::HardLight,
            BlendMode::Difference,
            BlendMode::Exclusion,
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
        ];
        ALL.into_iter().find(|m| m.key() == wanted)
    }
}

/// How a clip's picture combines with the tracks under it (original
/// `ClipBlend`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipBlend {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "default_blend_mode")]
    pub mode: BlendMode,
    /// 0...100.
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_blend_mode() -> BlendMode {
    BlendMode::Screen
}

fn default_opacity() -> f64 {
    100.0
}

impl Default for ClipBlend {
    fn default() -> Self {
        ClipBlend {
            on: true,
            mode: BlendMode::Screen,
            opacity: 100.0,
            other: BTreeMap::new(),
        }
    }
}

impl ClipBlend {
    /// Normal at full opacity changes nothing.
    pub fn is_neutral(&self) -> bool {
        self.mode == BlendMode::Normal && self.opacity >= 100.0
    }
}

/// A clip's mask: a rectangle on its picture (original `ClipMask`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipMask {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "default_half")]
    pub x: f64,
    #[serde(default = "default_half")]
    pub y: f64,
    #[serde(default = "default_mask_size")]
    pub width: f64,
    #[serde(default = "default_mask_size")]
    pub height: f64,
    /// Degrees, clockwise.
    #[serde(default)]
    pub rotation: f64,
    #[serde(default)]
    pub feather: f64,
    #[serde(default)]
    pub corners: f64,
    #[serde(rename = "keepOutside", default)]
    pub keep_outside: bool,
    /// A soft shadow under the masked picture, 0-100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<f64>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_half() -> f64 {
    0.5
}

fn default_mask_size() -> f64 {
    0.6
}

impl Default for ClipMask {
    fn default() -> Self {
        ClipMask {
            on: true,
            x: 0.5,
            y: 0.5,
            width: 0.6,
            height: 0.6,
            rotation: 0.0,
            feather: 0.0,
            corners: 0.0,
            keep_outside: false,
            shadow: None,
            other: BTreeMap::new(),
        }
    }
}

impl ClipMask {
    /// The shadow it casts, in `TextShadow`'s terms (original `dropShadow`).
    pub fn drop_shadow(&self) -> Option<TextShadow> {
        let s = self.shadow?;
        if s <= 0.0 {
            return None;
        }
        let k = s.min(100.0) / 100.0;
        Some(TextShadow {
            on: true,
            color: crate::text::Rgba::BLACK,
            opacity: 0.8 * k,
            blur: 12.0 + 48.0 * k,
            distance: 4.0 + 14.0 * k,
            angle: None,
            other: BTreeMap::new(),
        })
    }
}

/// Hue/Saturation ranges (original `HueSaturation.Range`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HueRange {
    Master,
    Reds,
    Yellows,
    Greens,
    Cyans,
    Blues,
    Magentas,
}

impl HueRange {
    pub const ALL: [HueRange; 7] = [
        HueRange::Master,
        HueRange::Reds,
        HueRange::Yellows,
        HueRange::Greens,
        HueRange::Cyans,
        HueRange::Blues,
        HueRange::Magentas,
    ];

    /// The middle of the range on the colour wheel (nil for Master).
    pub fn hue(self) -> Option<f64> {
        match self {
            HueRange::Master => None,
            HueRange::Reds => Some(0.0),
            HueRange::Yellows => Some(60.0),
            HueRange::Greens => Some(120.0),
            HueRange::Cyans => Some(180.0),
            HueRange::Blues => Some(240.0),
            HueRange::Magentas => Some(300.0),
        }
    }
}

/// One hue range's shift (original `HueSaturation.Shift`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct HueShift {
    /// Degrees, -180...180.
    #[serde(default)]
    pub hue: f64,
    /// -100...100.
    #[serde(default)]
    pub saturation: f64,
    /// -100...100.
    #[serde(default)]
    pub lightness: f64,
}

impl HueShift {
    pub fn is_zero(&self) -> bool {
        self.hue == 0.0 && self.saturation == 0.0 && self.lightness == 0.0
    }
}

/// Hue/Saturation, as in Photoshop (original `HueSaturation`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HueSaturation {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default)]
    pub shifts: BTreeMap<HueRange, HueShift>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for HueSaturation {
    fn default() -> Self {
        HueSaturation {
            on: true,
            shifts: BTreeMap::new(),
            other: BTreeMap::new(),
        }
    }
}

impl HueSaturation {
    pub fn shift(&self, range: HueRange) -> HueShift {
        self.shifts.get(&range).copied().unwrap_or_default()
    }

    pub fn is_neutral(&self) -> bool {
        self.shifts.values().all(HueShift::is_zero)
    }
}

/// Levels, as in Photoshop's input sliders (original `LevelsAdjust`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelsAdjust {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default)]
    pub black: f64,
    #[serde(default = "default_white")]
    pub white: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midtones: Option<f64>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_white() -> f64 {
    255.0
}

impl Default for LevelsAdjust {
    fn default() -> Self {
        LevelsAdjust {
            on: true,
            black: 0.0,
            white: 255.0,
            midtones: None,
            other: BTreeMap::new(),
        }
    }
}

impl LevelsAdjust {
    pub const MIDTONE_RANGE: (f64, f64) = (0.01, 9.99);

    pub fn gamma(&self) -> f64 {
        self.midtones
            .unwrap_or(1.0)
            .clamp(Self::MIDTONE_RANGE.0, Self::MIDTONE_RANGE.1)
    }

    pub fn is_neutral(&self) -> bool {
        self.black <= 0.0 && self.white >= 255.0 && (self.gamma() - 1.0).abs() < 0.005
    }

    /// Where the middle line sits on the 0...255 scale (original `midPoint`).
    pub fn mid_point(&self) -> f64 {
        self.black + (self.white - self.black) * 0.5_f64.powf(self.gamma())
    }

    /// How near black or white the middle line may go (original `midRange`).
    pub fn mid_range(&self) -> (f64, f64) {
        let gap = 2.0_f64.min((self.white - self.black) / 4.0);
        (self.black + gap, self.white - gap)
    }

    /// The midtones (gamma) that put the middle line at `x` (original
    /// `midtones(at:)`). `None` when that's the middle.
    pub fn midtones_at(&self, x: f64) -> Option<f64> {
        let (lo, hi) = self.mid_range();
        let x = x.clamp(lo, hi);
        if (x - (self.black + self.white) / 2.0).abs() <= 0.5 {
            return None;
        }
        let u = (x - self.black) / (self.white - self.black).max(1e-6);
        Some((u.ln() / 0.5_f64.ln()).clamp(Self::MIDTONE_RANGE.0, Self::MIDTONE_RANGE.1))
    }
}

/// Film grain (original `FilmGrain`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilmGrain {
    #[serde(default = "default_true")]
    pub on: bool,
    /// How strong, 0...100: 45 is fine cinematic grain.
    #[serde(default = "default_grain_amount")]
    pub amount: f64,
    /// How big the grains are, 0...100.
    #[serde(default = "default_grain_size")]
    pub size: f64,
    /// How uneven, 0...100.
    #[serde(default = "default_grain_roughness")]
    pub roughness: f64,
    /// How much colour is in it, 0...100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma: Option<f64>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_grain_amount() -> f64 {
    45.0
}

fn default_grain_size() -> f64 {
    30.0
}

fn default_grain_roughness() -> f64 {
    10.0
}

impl Default for FilmGrain {
    fn default() -> Self {
        FilmGrain {
            on: true,
            amount: 45.0,
            size: 30.0,
            roughness: 10.0,
            chroma: None,
            other: BTreeMap::new(),
        }
    }
}

impl FilmGrain {
    pub fn colour(&self) -> f64 {
        self.chroma.unwrap_or(10.0)
    }
}

/// Green screen (or blue) (original `ChromaKey`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChromaKey {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default)]
    pub blue: bool,
    #[serde(default = "default_key_threshold")]
    pub threshold: f64,
    #[serde(default = "default_key_feather")]
    pub feather: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_key_threshold() -> f64 {
    40.0
}

fn default_key_feather() -> f64 {
    10.0
}

impl Default for ChromaKey {
    fn default() -> Self {
        ChromaKey {
            on: true,
            blue: false,
            threshold: 40.0,
            feather: 10.0,
            other: BTreeMap::new(),
        }
    }
}

/// Voice Isolation (original `VoiceIsolation`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceIsolation {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "default_voice_amount")]
    pub amount: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_voice_amount() -> f64 {
    100.0
}

impl Default for VoiceIsolation {
    fn default() -> Self {
        VoiceIsolation {
            on: true,
            amount: 100.0,
            other: BTreeMap::new(),
        }
    }
}

impl VoiceIsolation {
    /// What a file's two made-ahead sounds play at: the voice, and
    /// everything else (original `mix`).
    pub fn mix(&self) -> (f64, f64) {
        (1.0, 1.0 - self.amount.clamp(0.0, 100.0) / 100.0)
    }
}

/// A clip's equalizer: bass, mid and treble, each boosted or cut, and a low
/// cut under the rumble (original `Equalizer`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Equalizer {
    /// Off keeps the settings and leaves the sound alone.
    pub on: bool,
    #[serde(rename = "cutRumble")]
    pub cut_rumble: bool,
    pub bass: f64,
    pub mid: f64,
    pub treble: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

/// One equalizer band as the filter plays it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqualizerBand {
    pub hz: f64,
    pub db: f64,
    pub q: f64,
}

/// The equalizer presets the inspector offers (original `Equalizer.Preset`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqualizerPreset {
    ClearerVoice,
    BackgroundMusic,
    Fuller,
    Crisper,
    PhoneCall,
}

impl EqualizerPreset {
    /// The original's `CaseIterable` order (`Equalizer.swift:13–14`):
    /// clearerVoice, backgroundMusic, fuller, crisper, phoneCall.
    pub const ALL: [EqualizerPreset; 5] = [
        EqualizerPreset::ClearerVoice,
        EqualizerPreset::BackgroundMusic,
        EqualizerPreset::Fuller,
        EqualizerPreset::Crisper,
        EqualizerPreset::PhoneCall,
    ];

    pub fn title(self) -> &'static str {
        match self {
            EqualizerPreset::ClearerVoice => "Clearer Voice",
            EqualizerPreset::BackgroundMusic => "Background Music",
            EqualizerPreset::PhoneCall => "Phone Call",
            EqualizerPreset::Fuller => "Fuller",
            EqualizerPreset::Crisper => "Crisper",
        }
    }

    /// The name agents use: `clearer_voice`.
    pub fn key(self) -> String {
        self.title().to_lowercase().replace(' ', "_")
    }

    pub fn equalizer(self) -> Equalizer {
        match self {
            EqualizerPreset::ClearerVoice => Equalizer::new(-2.0, 1.5, 2.5, true),
            EqualizerPreset::BackgroundMusic => Equalizer::new(1.0, -4.0, 1.5, false),
            EqualizerPreset::PhoneCall => Equalizer::new(-12.0, 4.0, -12.0, true),
            EqualizerPreset::Fuller => Equalizer::new(3.0, -1.0, -3.0, false),
            EqualizerPreset::Crisper => Equalizer::new(-1.0, 1.0, 4.0, false),
        }
    }
}

impl Default for Equalizer {
    fn default() -> Self {
        Equalizer::new(0.0, 0.0, 0.0, false)
    }
}

impl Equalizer {
    pub const DB_RANGE: (f64, f64) = (-12.0, 12.0);
    pub const RUMBLE_HZ: f64 = 80.0;
    pub const RUMBLE_Q: f64 = 0.71;

    pub fn new(bass: f64, mid: f64, treble: f64, cut_rumble: bool) -> Equalizer {
        Equalizer {
            on: true,
            cut_rumble,
            bass,
            mid,
            treble,
            other: BTreeMap::new(),
        }
    }

    /// Clamps the three band gains to the allowed range; a non-finite gain
    /// becomes 0 dB so a NaN can never reach the filter.
    pub fn clamped(mut self) -> Equalizer {
        let clamp = |v: f64| {
            if v.is_finite() {
                v.clamp(Self::DB_RANGE.0, Self::DB_RANGE.1)
            } else {
                0.0
            }
        };
        self.bass = clamp(self.bass);
        self.mid = clamp(self.mid);
        self.treble = clamp(self.treble);
        self
    }

    /// Whether every band gain is a finite number.
    pub fn is_finite(&self) -> bool {
        self.bass.is_finite() && self.mid.is_finite() && self.treble.is_finite()
    }

    /// The bands the filter plays: a low shelf, a broad bell and a high
    /// shelf (original `bands`).
    pub fn bands(&self) -> [EqualizerBand; 3] {
        [
            EqualizerBand {
                hz: 150.0,
                db: self.bass,
                q: 0.7,
            },
            EqualizerBand {
                hz: 1000.0,
                db: self.mid,
                q: 0.7,
            },
            EqualizerBand {
                hz: 5000.0,
                db: self.treble,
                q: 0.7,
            },
        ]
    }

    /// It changes the sound: on, with the low cut or a slider off zero
    /// (original `active`).
    pub fn active(&self) -> bool {
        self.on && (self.cut_rumble || self.bands().iter().any(|b| b.db.abs() > 0.001))
    }

    /// The preset these settings are, if they're one (original `preset`).
    pub fn preset(&self) -> Option<EqualizerPreset> {
        let mut probe = self.clone();
        probe.on = true;
        EqualizerPreset::ALL
            .into_iter()
            .find(|preset| probe == preset.equalizer())
    }
}

/// Manual `Deserialize` so missing keys get the original's defaults and the
/// band gains are clamped on read, as `Equalizer.init(from:)` does.
impl<'de> Deserialize<'de> for Equalizer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default = "default_true")]
            on: bool,
            #[serde(rename = "cutRumble", default)]
            cut_rumble: bool,
            #[serde(default)]
            bass: Option<f64>,
            #[serde(default)]
            mid: Option<f64>,
            #[serde(default)]
            treble: Option<f64>,
            #[serde(flatten)]
            other: BTreeMap<String, Value>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(Equalizer {
            on: raw.on,
            cut_rumble: raw.cut_rumble,
            bass: raw.bass.unwrap_or(0.0),
            mid: raw.mid.unwrap_or(0.0),
            treble: raw.treble.unwrap_or(0.0),
            other: raw.other,
        }
        .clamped())
    }
}

/// A clip's equalizer over its stretch of the timeline (original
/// `EqualizerSpan`).
#[derive(Debug, Clone, PartialEq)]
pub struct EqualizerSpan {
    pub start: f64,
    pub end: f64,
    pub eq: Equalizer,
}

/// The properties copied with Copy Properties (⌥⌘C): the picture clip and
/// the sound clip of the copied selection, kept as snapshots
/// (original `EditorModel.copiedProperties`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CopiedProperties {
    pub picture: Option<crate::model::Clip>,
    pub sound: Option<crate::model::Clip>,
}

impl CopiedProperties {
    pub fn is_empty(&self) -> bool {
        self.picture.is_none() && self.sound.is_none()
    }

    /// Whether anything model-level is present besides the clips' bodies.
    pub fn has_any(&self) -> bool {
        !self.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_curve_maps_progress_and_names_match() {
        assert_eq!(FadeCurve::Linear.apply(0.25), 0.25);
        assert!((FadeCurve::EaseIn.apply(0.5) - 0.125).abs() < 1e-12);
        assert!((FadeCurve::EaseOut.apply(0.5) - 0.875).abs() < 1e-12);
        assert!((FadeCurve::Smooth.apply(0.5) - 0.5).abs() < 1e-12);
        assert_eq!(FadeCurve::EaseIn.label(), "Exponential");
        assert_eq!(FadeCurve::EaseOut.label(), "Logarithmic");
        assert_eq!(FadeCurve::Smooth.label(), "S-Curve");
        assert_eq!(FadeCurve::Linear.apply(-1.0), 0.0);
        assert_eq!(FadeCurve::Linear.apply(2.0), 1.0);
        let names: Vec<String> = [
            FadeCurve::Linear,
            FadeCurve::EaseIn,
            FadeCurve::EaseOut,
            FadeCurve::Smooth,
        ]
        .iter()
        .map(|c| serde_json::to_string(c).expect("json"))
        .collect();
        assert_eq!(
            names,
            ["\"linear\"", "\"easeIn\"", "\"easeOut\"", "\"smooth\""]
        );
    }

    #[test]
    fn zoom_move_milestones_and_fit_shift_scale() {
        let mut z = ZoomMove::starter(ZoomMode::ZoomIn, 8.0);
        assert_eq!((z.p1, z.p2, z.p3, z.p4), (0.0, 2.0, 8.0, 8.0));
        assert_eq!(z.amount(0.0), 0.0);
        assert!((z.amount(1.0) - 0.5).abs() < 1e-12);
        assert_eq!(z.amount(2.0), 1.0);
        assert_eq!(z.amount(8.0), 1.0);
        assert_eq!(z.zoomed_time(8.0), 2.0);
        assert_eq!(z.start_scale(), 1.0);
        z.shift(1.0, 7.0);
        assert_eq!((z.p1, z.p2), (0.0, 1.0));
        let scaled = z.scaled(7.0, 14.0);
        assert_eq!((scaled.p1, scaled.p2), (0.0, 2.0));

        let out = ZoomMove::starter(ZoomMode::ZoomOut, 8.0);
        assert_eq!((out.p3, out.p4), (6.0, 8.0));
        assert!((out.amount(4.0) - 1.0).abs() < 1e-12);
        assert!((out.amount(7.0) - 0.5).abs() < 1e-12);
        assert_eq!(out.amount(8.0), 0.0);

        let both = ZoomMove::starter(ZoomMode::InOut, 8.0);
        assert_eq!(both.amount(0.0), 0.0);
        assert_eq!(both.amount(2.0), 1.0);
        assert!((both.amount(5.0) - 1.0).abs() < 1e-12);
        assert_eq!(both.amount(8.0), 0.0);
    }

    #[test]
    fn transform_at_applies_zoom_and_axis_moves() {
        let mut t = ClipTransform {
            scale: 2.0,
            ..Default::default()
        };
        t.zoom = Some(ZoomMove::starter(ZoomMode::ZoomIn, 4.0));
        let mid = t.at(0.5).expect("zoomed");
        assert!((mid.scale - 1.0 - 0.5 * 1.0).abs() < 1e-12, "{}", mid.scale);
        assert!(t.at(0.0).is_none() || t.at(0.0).map(|c| c.scale).unwrap_or(1.0) <= 1.0);
        let identity = ClipTransform::default();
        assert!(identity.is_identity());
        assert!(identity.at(1.0).is_none());

        let mut offset = ClipTransform {
            scale: 2.0,
            x: 0.9,
            ..Default::default()
        };
        assert_eq!(
            offset.zoomed_offset(),
            (0.5, 0.0),
            "clamped to cover the frame"
        );
        offset.clamp_offsets();
        assert_eq!(offset.x, 0.5);
        assert_eq!(offset.axis_reach(), 0.5);

        let mut m = AxisMove::starter(ZoomMode::ZoomIn, 0.0, 4.0);
        m.fit(4.0);
        assert_eq!(m.amount(0.0), 0.0);
        assert_eq!(m.amount(1.0), 1.0);
        assert_eq!(m.target_time(4.0), 1.0);
    }

    #[test]
    fn blend_modes_round_trip_through_keys() {
        for mode in [
            BlendMode::Normal,
            BlendMode::ColorBurn,
            BlendMode::SoftLight,
            BlendMode::Luminosity,
        ] {
            assert_eq!(BlendMode::from_key(&mode.key()), Some(mode));
        }
        assert_eq!(BlendMode::ColorBurn.key(), "color_burn");
        assert_eq!(BlendMode::SoftLight.key(), "soft_light");
        let blend: ClipBlend =
            serde_json::from_str(r#"{"mode":"softLight","opacity":50}"#).expect("blend");
        assert_eq!(blend.mode, BlendMode::SoftLight);
        assert_eq!(blend.opacity, 50.0);
        assert!(!blend.is_neutral());
        assert!(!ClipBlend::default().is_neutral(), "default is Screen");
        let normal = ClipBlend {
            mode: BlendMode::Normal,
            ..Default::default()
        };
        assert!(normal.is_neutral());
    }

    #[test]
    fn hue_saturation_levels_grain_and_mask_defaults() {
        let hs: HueSaturation =
            serde_json::from_str(r#"{"shifts":{"reds":{"hue":30,"saturation":-20}}}"#).expect("hs");
        assert_eq!(hs.shift(HueRange::Reds).hue, 30.0);
        assert!(hs.shift(HueRange::Blues).is_zero());
        assert!(!hs.is_neutral());
        assert!(HueSaturation::default().is_neutral());

        let lv: LevelsAdjust =
            serde_json::from_str(r#"{"black":10,"white":240,"midtones":1.5}"#).expect("lv");
        assert!((lv.gamma() - 1.5).abs() < 1e-12);
        assert!(!lv.is_neutral());
        assert!((lv.mid_point() - (10.0 + 230.0 * 0.5_f64.powf(1.5))).abs() < 1e-9);
        assert_eq!(lv.midtones_at((10.0 + 240.0) / 2.0), None);
        let mid_x = lv.mid_point();
        assert!((mid_x - (10.0 + 230.0 * 0.5_f64.powf(1.5))).abs() < 1e-9);
        let m = lv.midtones_at(mid_x).expect("gamma for the midpoint");
        assert!((m - 1.5).abs() < 1e-6, "{m}");
        assert!(LevelsAdjust::default().is_neutral());

        let grain: FilmGrain = serde_json::from_str(r#"{"amount":20}"#).expect("grain");
        assert_eq!(grain.size, 30.0);
        assert_eq!(grain.colour(), 10.0);
        assert_eq!(
            FilmGrain {
                chroma: Some(50.0),
                ..Default::default()
            }
            .colour(),
            50.0
        );

        let mask: ClipMask = serde_json::from_str(r#"{"shadow":50}"#).expect("mask");
        let shadow = mask.drop_shadow().expect("shadow");
        assert!((shadow.opacity - 0.4).abs() < 1e-12);
        assert_eq!(mask.width, 0.6);
        assert!(ClipMask::default().drop_shadow().is_none());
        let key: ChromaKey = serde_json::from_str("{}").expect("key");
        assert_eq!((key.threshold, key.feather, key.blue), (40.0, 10.0, false));
        let voice: VoiceIsolation = serde_json::from_str(r#"{"amount":25}"#).expect("voice");
        assert_eq!(voice.mix(), (1.0, 0.75));
    }

    #[test]
    fn equalizer_presets_clamp_and_activity() {
        assert!(!Equalizer::default().active());
        let clear = EqualizerPreset::ClearerVoice.equalizer();
        assert_eq!(clear.preset(), Some(EqualizerPreset::ClearerVoice));
        assert!(clear.active());
        assert_eq!(EqualizerPreset::ClearerVoice.key(), "clearer_voice");
        assert_eq!(
            EqualizerPreset::BackgroundMusic.equalizer().preset(),
            Some(EqualizerPreset::BackgroundMusic)
        );
        let order: Vec<&str> = EqualizerPreset::ALL.iter().map(|p| p.title()).collect();
        assert_eq!(
            order,
            [
                "Clearer Voice",
                "Background Music",
                "Fuller",
                "Crisper",
                "Phone Call"
            ],
            "presets keep the original's CaseIterable order"
        );
        assert_eq!(
            Equalizer::new(f64::NAN, 99.0, -99.0, false).clamped(),
            Equalizer::new(0.0, 12.0, -12.0, false)
        );
        let bands = clear.bands();
        assert_eq!(
            (bands[0].hz, bands[1].hz, bands[2].hz),
            (150.0, 1000.0, 5000.0)
        );
        let parsed: Equalizer =
            serde_json::from_str(r#"{"bass":99,"mid":-99,"treble":3,"mystery":true}"#).expect("eq");
        assert_eq!((parsed.bass, parsed.mid, parsed.treble), (12.0, -12.0, 3.0));
        assert_eq!(parsed.other.get("mystery"), Some(&Value::from(true)));
        let mut off = Equalizer::new(3.0, 0.0, 0.0, false);
        off.on = false;
        assert!(!off.active());
        assert_eq!(off.preset(), None);
        let rumble = Equalizer::new(0.0, 0.0, 0.0, true);
        assert!(rumble.active());
        assert_eq!(rumble.preset(), None);
        assert_eq!(Equalizer::default().clamped(), Equalizer::default());
        assert_eq!(Equalizer::RUMBLE_HZ, 80.0);
    }

    #[test]
    fn unknown_fields_survive_in_transform_and_effects() {
        let t: ClipTransform =
            serde_json::from_str(r#"{"scale":2,"xMove":{"mode":"in","from":-0.2,"p1":0,"p2":1,"p3":3,"p4":4},"future":1}"#)
                .expect("transform");
        assert_eq!(t.x_move.as_ref().expect("xMove").from, -0.2);
        assert_eq!(t.other.get("future"), Some(&Value::from(1)));
        let back = serde_json::to_value(&t).expect("json");
        assert!(back.get("xMove").is_some());
        assert_eq!(back["future"], 1);
    }
}

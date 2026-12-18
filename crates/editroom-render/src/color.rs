//! Colour grading: the primitive operations, the built-in looks and the
//! three-way colour wheels, ported from the original `Model/ColorGrade.swift`
//! (`GradeRecipe`, `BuiltInLook`, `LookMath`, `WheelPoint`, `GradeBaker`).
//!
//! Values are Rec.709-encoded 0...1, like the original. A grade is either a
//! built-in look by name, or a `.cube` file path (whose [`CubeLut`] the
//! caller passes to [`GradeParams::apply_rgb`] / [`GradeParams::apply_frame`]),
//! then the user's five basic adjustments and wheels on top. The look is
//! mixed by `look_intensity`; the user's recipe is applied last.
//!
//! The original bakes a 32³ cube and looks pixels up in it; this crate
//! evaluates the same maths per pixel (more accurate, no 32³ quantisation)
//! while keeping the formula order identical.

use crate::frame::Frame;
use crate::lut::CubeLut;

/// A tint wheel's position inside the unit circle: x right, y down. Red sits
/// at 0°, green at 120°, blue at 240° (`WheelPoint` in the original).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelPoint {
    pub x: f32,
    pub y: f32,
}

impl WheelPoint {
    /// The RGB offset this wheel position adds, before weighting by tonal
    /// range: radius (clamped to 1) × 0.22, projected on the three axes.
    pub fn offset(&self) -> [f32; 3] {
        let m = (self.x * self.x + self.y * self.y).sqrt().min(1.0) * 0.22;
        if m <= 0.0 {
            return [0.0, 0.0, 0.0];
        }
        let a = self.y.atan2(self.x);
        let third = 2.0 * std::f32::consts::PI / 3.0;
        [a.cos() * m, (a - third).cos() * m, (a + third).cos() * m]
    }
}

/// A level (shadows/midtones/highlights brightness, -100...100) as the even
/// grey offset it adds to its range: ±100 is ±0.2.
pub fn level_offset(level: f32) -> f32 {
    level.clamp(-100.0, 100.0) / 100.0 * 0.2
}

/// Per-clip colour correction: optional look, five basic adjustments and
/// three tint wheels (the original `ColorGrade` struct).
#[derive(Clone, Debug, PartialEq)]
pub struct GradeParams {
    /// A built-in look's name (see [`builtin_look_names`]), or the path of a
    /// `.cube` file. `None` for no look.
    pub look: Option<String>,
    /// Strength of the look (0...1); 1.0 by default.
    pub look_intensity: f32,
    /// Stops, -2...2.
    pub exposure: f32,
    /// -50...50.
    pub contrast: f32,
    /// -100...100.
    pub saturation: f32,
    /// -50...50, negative is cooler.
    pub temperature: f32,
    /// -50...50, positive is toward magenta.
    pub tint: f32,
    pub shadows: WheelPoint,
    pub midtones: WheelPoint,
    pub highlights: WheelPoint,
    /// Brightness of each tonal range, -100...100.
    pub shadows_level: f32,
    pub midtones_level: f32,
    pub highlights_level: f32,
    /// Switched off (Grade's eye): kept, but shown and exported without it.
    pub off: bool,
    /// A `.cube` look made for Log footage (kept for fidelity; this CPU
    /// compositor works on Rec.709 input and does not convert Log itself).
    pub look_is_log: bool,
}

impl Default for GradeParams {
    fn default() -> Self {
        GradeParams {
            look: None,
            look_intensity: 1.0,
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: WheelPoint::default(),
            midtones: WheelPoint::default(),
            highlights: WheelPoint::default(),
            shadows_level: 0.0,
            midtones_level: 0.0,
            highlights_level: 0.0,
            off: false,
            look_is_log: false,
        }
    }
}

impl GradeParams {
    /// No look and every adjustment at zero (the original `isNeutral`; the
    /// look's strength does not count without a look, and `off`/`look_is_log`
    /// are ignored).
    pub fn is_neutral(&self) -> bool {
        let look_intensity = if self.look.is_none() {
            GradeParams::default().look_intensity
        } else {
            self.look_intensity
        };
        *self
            == GradeParams {
                look: None,
                look_intensity,
                look_is_log: false,
                off: false,
                ..GradeParams::default()
            }
    }

    /// Whether applying this grade can change any pixel (false when `off` or
    /// neutral or a neutral no-op).
    pub fn changes_pixels(&self) -> bool {
        !self.off && !self.is_neutral()
    }

    /// Applies the grade to one RGB triple (0...1). `cube_look` is the parsed
    /// `.cube` table when `look` names a file rather than a built-in look;
    /// unknown looks without a table are skipped.
    pub fn apply_rgb(&self, rgb: [f32; 3], cube_look: Option<&CubeLut>) -> [f32; 3] {
        if self.off {
            return rgb;
        }
        let mut c = rgb;
        let mix = self.look_intensity.clamp(0.0, 1.0);
        if mix > 0.0
            && let Some(look) = self.look.as_deref()
        {
            let looked: Option<[f64; 3]> = if let Some(recipe) = builtin_look(look) {
                Some(recipe.apply([f64::from(c[0]), f64::from(c[1]), f64::from(c[2])]))
            } else {
                cube_look.map(|lut| {
                    let out = lut.sample(c);
                    [f64::from(out[0]), f64::from(out[1]), f64::from(out[2])]
                })
            };
            if let Some(looked) = looked {
                c = [
                    c[0] + (looked[0] as f32 - c[0]) * mix,
                    c[1] + (looked[1] as f32 - c[1]) * mix,
                    c[2] + (looked[2] as f32 - c[2]) * mix,
                ];
            }
        }
        let user = GradeRecipe {
            exposure: f64::from(self.exposure),
            contrast: f64::from(self.contrast),
            saturation: f64::from(self.saturation),
            temperature: f64::from(self.temperature),
            tint: f64::from(self.tint),
            shadows: plus3(self.shadows.offset(), level_offset(self.shadows_level)),
            midtones: plus3(self.midtones.offset(), level_offset(self.midtones_level)),
            highlights: plus3(
                self.highlights.offset(),
                level_offset(self.highlights_level),
            ),
            lift: [0.0; 3],
            fade: 0.0,
            custom: None,
        };
        let out = user.apply([f64::from(c[0]), f64::from(c[1]), f64::from(c[2])]);
        [
            clamp01(out[0] as f32),
            clamp01(out[1] as f32),
            clamp01(out[2] as f32),
        ]
    }

    /// Applies the grade to every pixel of `frame` in place. Alpha is
    /// untouched; a neutral or switched-off grade returns without touching
    /// anything.
    pub fn apply_frame(&self, frame: &mut Frame, cube_look: Option<&CubeLut>) {
        if !self.changes_pixels() {
            return;
        }
        for chunk in frame.data.as_chunks_mut::<4>().0 {
            let b = f32::from(chunk[0]) / 255.0;
            let g = f32::from(chunk[1]) / 255.0;
            let r = f32::from(chunk[2]) / 255.0;
            let out = self.apply_rgb([r, g, b], cube_look);
            chunk[2] = to_u8(out[0]);
            chunk[1] = to_u8(out[1]);
            chunk[0] = to_u8(out[2]);
        }
    }
}

fn plus3(offset: [f32; 3], level: f32) -> [f64; 3] {
    [
        f64::from(offset[0] + level),
        f64::from(offset[1] + level),
        f64::from(offset[2] + level),
    ]
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

fn to_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The primitive operations every look and user grade is made of (the
/// original `GradeRecipe`). Kept in f64 like the original so the look
/// constants keep their precision.
#[derive(Clone, Debug)]
struct GradeRecipe {
    exposure: f64,
    contrast: f64,
    saturation: f64,
    temperature: f64,
    tint: f64,
    shadows: [f64; 3],
    midtones: [f64; 3],
    highlights: [f64; 3],
    lift: [f64; 3],
    fade: f64,
    custom: Option<LookKind>,
}

impl GradeRecipe {
    fn apply(&self, rgb: [f64; 3]) -> [f64; 3] {
        if let Some(kind) = self.custom {
            return kind.apply(rgb);
        }
        let [mut r, mut g, mut b] = rgb;
        let gain = 2f64.powf(self.exposure);
        r *= gain;
        g *= gain;
        b *= gain;
        let t = self.temperature / 50.0 * 0.12;
        let ti = self.tint / 50.0 * 0.1;
        r += t;
        b -= t;
        g -= ti;
        // Tonal weights from luma: shadows fall off toward white, highlights toward black.
        let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
        let sh = 1.0 - l;
        let mid = 4.0 * l * (1.0 - l);
        r += self.shadows[0] * sh + self.midtones[0] * mid + self.highlights[0] * l + self.lift[0];
        g += self.shadows[1] * sh + self.midtones[1] * mid + self.highlights[1] * l + self.lift[1];
        b += self.shadows[2] * sh + self.midtones[2] * mid + self.highlights[2] * l + self.lift[2];
        let k = 1.0 + self.contrast / 50.0 * 0.6;
        r = (r - 0.5) * k + 0.5;
        g = (g - 0.5) * k + 0.5;
        b = (b - 0.5) * k + 0.5;
        if self.fade != 0.0 {
            r = r * (1.0 - self.fade) + self.fade;
            g = g * (1.0 - self.fade) + self.fade;
            b = b * (1.0 - self.fade) + self.fade;
        }
        let l2 = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let s = 1.0 + self.saturation / 100.0;
        [l2 + (r - l2) * s, l2 + (g - l2) * s, l2 + (b - l2) * s]
    }
}

/// The looks that need more than `GradeRecipe`'s linear steps.
#[derive(Clone, Copy, Debug)]
enum LookKind {
    GoldenHour,
    FilmPrint,
    Pastel,
    BleachBypass,
}

impl LookKind {
    fn apply(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            LookKind::GoldenHour => {
                let c = split(c, [-0.012, 0.0, 0.03], [0.085, 0.04, -0.06]);
                let c = look_contrast(c, 0.08);
                saturate(c, 1.08)
            }
            LookKind::FilmPrint => film_print(c),
            LookKind::BleachBypass => {
                let c = saturate(each(c, clamp01_f64), 0.42);
                let c = look_contrast(c, 0.42);
                add(c, [-0.01, 0.0, 0.008])
            }
            LookKind::Pastel => {
                let c = each(c, |x| clamp01_f64(x).powf(0.8));
                let c = look_contrast(c, -0.36);
                let c = look_fade(c, 0.14);
                let c = split(c, [0.03, 0.0, 0.05], [0.01, 0.0, 0.012]);
                saturate(c, 0.8)
            }
        }
    }
}

/// Built-in look names in the menu order of the original (`BuiltInLook.all`
/// followed by the retired "Faded" that projects may still carry).
pub fn builtin_look_names() -> &'static [&'static str] {
    &[
        "Warm film",
        "Golden hour",
        "Film print",
        "Teal and orange",
        "Pastel",
        "Bleach bypass",
        "Mono",
        "Cool night",
        "Faded",
    ]
}

/// Whether `name` is one of the built-in looks (case and punctuation
/// insensitive, so `filmPrint`, `goldenHour`, `bleachBypass` work too).
pub fn is_builtin_look(name: &str) -> bool {
    builtin_look(name).is_some()
}

fn normalize_look_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn builtin_look(name: &str) -> Option<GradeRecipe> {
    let key = normalize_look_name(name);
    let recipe = match key.as_str() {
        "warmfilm" => GradeRecipe {
            contrast: 8.0,
            saturation: -8.0,
            temperature: 18.0,
            lift: [0.02, 0.0, -0.02],
            fade: 0.03,
            ..GradeRecipe::default()
        },
        "goldenhour" => GradeRecipe {
            custom: Some(LookKind::GoldenHour),
            ..GradeRecipe::default()
        },
        "filmprint" => GradeRecipe {
            custom: Some(LookKind::FilmPrint),
            ..GradeRecipe::default()
        },
        "tealandorange" | "tealorange" => GradeRecipe {
            contrast: 12.0,
            saturation: 10.0,
            shadows: [-0.05, 0.01, 0.05],
            highlights: [0.06, 0.01, -0.05],
            ..GradeRecipe::default()
        },
        "pastel" => GradeRecipe {
            custom: Some(LookKind::Pastel),
            ..GradeRecipe::default()
        },
        "bleachbypass" => GradeRecipe {
            custom: Some(LookKind::BleachBypass),
            ..GradeRecipe::default()
        },
        "mono" => GradeRecipe {
            contrast: 14.0,
            saturation: -100.0,
            ..GradeRecipe::default()
        },
        "coolnight" => GradeRecipe {
            exposure: -0.25,
            contrast: 6.0,
            saturation: -15.0,
            temperature: -22.0,
            ..GradeRecipe::default()
        },
        "faded" => GradeRecipe {
            contrast: -18.0,
            saturation: -20.0,
            fade: 0.07,
            ..GradeRecipe::default()
        },
        _ => return None,
    };
    Some(recipe)
}

impl Default for GradeRecipe {
    fn default() -> Self {
        GradeRecipe {
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: [0.0; 3],
            midtones: [0.0; 3],
            highlights: [0.0; 3],
            lift: [0.0; 3],
            fade: 0.0,
            custom: None,
        }
    }
}

fn clamp01_f64(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

fn luma(c: [f64; 3]) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn each(c: [f64; 3], f: impl Fn(f64) -> f64) -> [f64; 3] {
    [f(c[0]), f(c[1]), f(c[2])]
}

/// Positive adds an S-curve; negative flattens (`LookMath.contrast`).
fn look_contrast(c: [f64; 3], k: f64) -> [f64; 3] {
    each(c, |x| {
        let x = clamp01_f64(x);
        let s = x * x * (3.0 - 2.0 * x);
        clamp01_f64(x + k * (s - x) * 2.0)
    })
}

fn look_fade(c: [f64; 3], f: f64) -> [f64; 3] {
    each(c, |x| f + (1.0 - f) * x)
}

fn saturate(c: [f64; 3], s: f64) -> [f64; 3] {
    let l = luma(c);
    each(c, |x| clamp01_f64(l + s * (x - l)))
}

fn add(c: [f64; 3], t: [f64; 3]) -> [f64; 3] {
    add_w(c, t, 1.0)
}

fn add_w(c: [f64; 3], t: [f64; 3], w: f64) -> [f64; 3] {
    [
        clamp01_f64(c[0] + t[0] * w),
        clamp01_f64(c[1] + t[1] * w),
        clamp01_f64(c[2] + t[2] * w),
    ]
}

/// Tints that land mostly in the shadows and mostly in the highlights
/// (`LookMath.split`).
fn split(c: [f64; 3], shadows: [f64; 3], highlights: [f64; 3]) -> [f64; 3] {
    let l = clamp01_f64(luma(c));
    add_w(add_w(c, shadows, (1.0 - l) * (1.0 - l)), highlights, l * l)
}

fn to_hsv(c: [f64; 3]) -> (f64, f64, f64) {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let mut h = 0.0;
    if d > 1e-6 {
        if mx == c[0] {
            h = 60.0 * ((c[1] - c[2]) / d).rem_euclid(6.0);
        } else if mx == c[1] {
            h = 60.0 * ((c[2] - c[0]) / d + 2.0);
        } else {
            h = 60.0 * ((c[0] - c[1]) / d + 4.0);
        }
    }
    if h < 0.0 {
        h += 360.0;
    }
    let s = if mx > 0.0 { d / mx } else { 0.0 };
    (h, s, mx)
}

fn from_hsv(h: f64, s: f64, v: f64) -> [f64; 3] {
    let h = h.rem_euclid(360.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    if h < 60.0 {
        [c + m, x + m, m]
    } else if h < 120.0 {
        [x + m, c + m, m]
    } else if h < 180.0 {
        [m, c + m, x + m]
    } else if h < 240.0 {
        [m, x + m, c + m]
    } else if h < 300.0 {
        [x + m, m, c + m]
    } else {
        [c + m, m, x + m]
    }
}

/// Shifts the hue and scales saturation/brightness of colours near `center`,
/// fading out over `width` degrees and leaving greys alone (`LookMath.hueBand`).
fn hue_band(c: [f64; 3], center: f64, width: f64, shift: f64, sat: f64, value: f64) -> [f64; 3] {
    let (mut h, mut s, mut v) = to_hsv(c);
    let mut d = (h - center).abs();
    if d > 180.0 {
        d = 360.0 - d;
    }
    if d >= width {
        return c;
    }
    let w = (0.5 + 0.5 * (d / width * std::f64::consts::PI).cos()) * (s * 2.5).min(1.0);
    h = (h + shift * w + 360.0).rem_euclid(360.0);
    s = clamp01_f64(s * (1.0 + (sat - 1.0) * w));
    v = clamp01_f64(v * (1.0 + (value - 1.0) * w));
    from_hsv(h, s, v)
}

/// Settings of the print-film look, in the original's order:
/// warmth (r, g, b), gamma, skin hue/saturation, green hue/saturation,
/// blue hue/saturation, shadow tint (r, g, b), highlight tint (r, g, b),
/// contrast, saturation, red saturation and brightness.
const FILM_PRINT_SETTINGS: [f64; 20] = [
    0.1260, 0.0872, 0.1130, 0.9273, 4.3723, 1.1754, -6.7912, 0.8993, -3.0058, 1.0943, -0.2338,
    -0.1982, -0.2908, -0.1016, -0.0275, -0.0710, 0.1846, 0.8248, 1.0324, 1.0304,
];

fn film_print(c: [f64; 3]) -> [f64; 3] {
    let p = FILM_PRINT_SETTINGS;
    let mut c = add(each(c, clamp01_f64), [p[0], p[1], p[2]]);
    c = each(c, |x| clamp01_f64(x).powf(p[3]));
    c = hue_band(c, 28.0, 22.0, p[4], p[5], 1.0);
    c = hue_band(c, 110.0, 60.0, p[6], p[7], 1.0);
    c = hue_band(c, 210.0, 45.0, p[8], p[9], 1.0);
    c = split(c, [p[10], p[11], p[12]], [p[13], p[14], p[15]]);
    c = look_contrast(c, p[16]);
    c = saturate(c, p[17]);
    c = hue_band(c, 356.0, 20.0, 0.0, p[18], p[19]);
    look_fade(c, 0.035)
}

/// A grade baked into a 33³ RGB cube, the way the original `GradeBaker`
/// does it: the look and the user's recipe are evaluated once per grid
/// point, then each pixel is a single trilinear lookup. The compositor
/// caches one per graded layer so frames cost a lookup, not the look maths.
#[derive(Clone, Debug)]
pub struct BakedGrade {
    dimension: usize,
    values: Vec<f32>,
}

impl BakedGrade {
    /// Grid points per axis (the original `GradeCube.dimension` is 32; 33
    /// puts grid points exactly on 0 and 1).
    pub const DIMENSION: usize = 33;

    /// Bakes `params` (and its `.cube` look, if any) into a table. Returns
    /// `None` when the grade changes nothing.
    pub fn bake(params: &GradeParams, cube_look: Option<&CubeLut>) -> Option<BakedGrade> {
        if !params.changes_pixels() {
            return None;
        }
        let n = Self::DIMENSION;
        let d = (n - 1) as f32;
        let mut values = vec![0.0f32; n * n * n * 3];
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let out =
                        params.apply_rgb([r as f32 / d, g as f32 / d, b as f32 / d], cube_look);
                    let index = ((b * n + g) * n + r) * 3;
                    values[index] = out[0];
                    values[index + 1] = out[1];
                    values[index + 2] = out[2];
                }
            }
        }
        Some(BakedGrade {
            dimension: n,
            values,
        })
    }

    /// Grid points per axis.
    pub fn dimension(&self) -> usize {
        self.dimension
    }

    /// Wraps an already-baked RGB cube: `dimension` grid points per axis,
    /// `values` in red-fastest order `((b * n + g) * n + r) * 3 + channel`
    /// (the order `bake` and the original's `CIColorCube` data use). The
    /// compositor bakes Hue/Saturation + Levels and HDR source conversions
    /// into the same cube shape so every layer effect is one trilinear
    /// lookup. `None` when `values` does not fit `dimension`.
    pub fn from_cube(dimension: usize, values: Vec<f32>) -> Option<BakedGrade> {
        if dimension < 2 || values.len() != dimension * dimension * dimension * 3 {
            return None;
        }
        Some(BakedGrade { dimension, values })
    }

    /// Trilinear lookup of one RGB triple (0...1).
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let size = self.dimension;
        let n = (size - 1) as f32;
        let split = |v: f32| -> (usize, usize, f32) {
            let p = v.clamp(0.0, 1.0) * n;
            let i = (p.floor() as usize).min(size - 2);
            (i, i + 1, p - i as f32)
        };
        let (r0, r1, fr) = split(rgb[0]);
        let (g0, g1, fg) = split(rgb[1]);
        let (b0, b1, fb) = split(rgb[2]);
        let at = |r: usize, g: usize, b: usize, c: usize| -> f32 {
            self.values[((b * size + g) * size + r) * 3 + c]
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

    /// Applies the baked table to every pixel of `frame` in place.
    pub fn apply_frame(&self, frame: &mut Frame) {
        for chunk in frame.data.as_chunks_mut::<4>().0 {
            let b = f32::from(chunk[0]) / 255.0;
            let g = f32::from(chunk[1]) / 255.0;
            let r = f32::from(chunk[2]) / 255.0;
            let out = self.sample([r, g, b]);
            chunk[2] = to_u8(out[0]);
            chunk[1] = to_u8(out[1]);
            chunk[0] = to_u8(out[2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Rgba;

    fn frame_pixel(params: &GradeParams, rgb: [f32; 3]) -> [f32; 3] {
        let mut frame = Frame::filled(1, 1, Rgba::new(rgb[0], rgb[1], rgb[2], 1.0));
        params.apply_frame(&mut frame, None);
        let p = frame.get(0, 0);
        [p.r, p.g, p.b]
    }

    fn luma_of(rgb: [f32; 3]) -> f32 {
        0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
    }

    #[test]
    fn neutral_and_off_grades_leave_pixels_alone() {
        let base = [0.4, 0.5, 0.6];
        let neutral = GradeParams::default();
        assert!(neutral.is_neutral());
        assert_eq!(neutral.apply_rgb(base, None), base);
        let mut switched = GradeParams {
            exposure: 1.0,
            off: true,
            ..GradeParams::default()
        };
        assert!(!switched.is_neutral());
        assert_eq!(switched.apply_rgb(base, None), base);
        let mut frame = Frame::filled(1, 1, Rgba::new(base[0], base[1], base[2], 1.0));
        let before = frame.clone();
        switched.apply_frame(&mut frame, None);
        assert_eq!(frame, before);
        switched.off = false;
        assert!(switched.changes_pixels());
    }

    #[test]
    fn exposure_brightens_and_darkens_in_the_right_direction() {
        let base = [0.4, 0.4, 0.4];
        let up = GradeParams {
            exposure: 1.0,
            ..GradeParams::default()
        };
        let down = GradeParams {
            exposure: -1.0,
            ..GradeParams::default()
        };
        let raw = frame_pixel(&GradeParams::default(), base);
        let brighter = frame_pixel(&up, base);
        let darker = frame_pixel(&down, base);
        assert!(luma_of(brighter) > luma_of(raw) + 0.1);
        assert!(luma_of(darker) < luma_of(raw) - 0.1);
        // One stop doubles linear-ish encoded value: 0.4 → 0.8.
        assert!(
            (brighter[0] - 0.8).abs() < 0.02,
            "exposure +1: {brighter:?}"
        );
    }

    #[test]
    fn contrast_pushes_highlights_up_and_shadows_down() {
        let plus = GradeParams {
            contrast: 50.0,
            ..GradeParams::default()
        };
        let high = frame_pixel(&plus, [0.75, 0.75, 0.75]);
        let low = frame_pixel(&plus, [0.25, 0.25, 0.25]);
        assert!(high[0] > 0.75 + 0.05, "high brightens: {high:?}");
        assert!(low[0] < 0.25 - 0.05, "low darkens: {low:?}");
        // Mid grey is the pivot and stays put.
        let mid = frame_pixel(&plus, [0.5, 0.5, 0.5]);
        assert!(
            (mid[0] - 0.5).abs() < 0.005,
            "mid grey is the pivot: {mid:?}"
        );
    }

    #[test]
    fn saturation_changes_are_directional() {
        let color = [0.8, 0.3, 0.2];
        let more = frame_pixel(
            &GradeParams {
                saturation: 50.0,
                ..GradeParams::default()
            },
            color,
        );
        let less = frame_pixel(
            &GradeParams {
                saturation: -100.0,
                ..GradeParams::default()
            },
            color,
        );
        let spread = |c: [f32; 3]| c[0] - c[2];
        assert!(spread(more) > spread(color) + 0.1);
        assert!(
            spread(less).abs() < 0.01,
            "saturation -100 is grey: {less:?}"
        );
    }

    #[test]
    fn temperature_and_tint_move_the_expected_channels() {
        let base = [0.4, 0.4, 0.4];
        let warm = frame_pixel(
            &GradeParams {
                temperature: 50.0,
                ..GradeParams::default()
            },
            base,
        );
        assert!(
            warm[0] > warm[2] + 0.1,
            "warm adds red removes blue: {warm:?}"
        );
        let cool = frame_pixel(
            &GradeParams {
                temperature: -50.0,
                ..GradeParams::default()
            },
            base,
        );
        assert!(
            cool[2] > cool[0] + 0.1,
            "cool adds blue removes red: {cool:?}"
        );
        let magenta = frame_pixel(
            &GradeParams {
                tint: 50.0,
                ..GradeParams::default()
            },
            base,
        );
        assert!(
            magenta[1] < magenta[0],
            "positive tint pulls green down: {magenta:?}"
        );
    }

    #[test]
    fn wheel_offsets_follow_rgb_angles() {
        let red = WheelPoint { x: 1.0, y: 0.0 }.offset();
        assert!(red[0] > 0.1 && red[0] > red[1] && red[0] > red[2]);
        // Green sits at 120° (x = -0.5, y = +0.866), blue at 240°.
        let green = WheelPoint {
            x: -0.5,
            y: 0.8660254,
        }
        .offset();
        assert!(
            green[1] > green[0] && green[1] > green[2],
            "green wheel: {green:?}"
        );
        let blue = WheelPoint {
            x: -0.5,
            y: -0.8660254,
        }
        .offset();
        assert!(
            blue[2] > blue[0] && blue[2] > blue[1],
            "blue wheel: {blue:?}"
        );
        assert_eq!(WheelPoint { x: 0.0, y: 0.0 }.offset(), [0.0; 3]);
    }

    #[test]
    fn shadows_midtones_highlights_wheels_weight_by_luma() {
        let params = GradeParams {
            shadows: WheelPoint { x: 1.0, y: 0.0 },
            ..GradeParams::default()
        };
        let dark = frame_pixel(&params, [0.1, 0.1, 0.1]);
        let bright = frame_pixel(&params, [0.9, 0.9, 0.9]);
        assert!(dark[0] - 0.1 > 0.05, "shadow wheel moves darks: {dark:?}");
        assert!(
            (bright[0] - 0.9).abs() < 0.03,
            "shadow wheel barely touches brights: {bright:?}"
        );
        let levels_up = GradeParams {
            shadows_level: 60.0,
            ..GradeParams::default()
        };
        let lifted_dark = frame_pixel(&levels_up, [0.1, 0.1, 0.1]);
        let lifted_bright = frame_pixel(&levels_up, [0.9, 0.9, 0.9]);
        assert!(lifted_dark[0] - 0.1 > lifted_bright[0] - 0.9 + 0.01);
        let levels_down = GradeParams {
            highlights_level: -60.0,
            ..GradeParams::default()
        };
        let pulled_bright = frame_pixel(&levels_down, [0.9, 0.9, 0.9]);
        let pulled_dark = frame_pixel(&levels_down, [0.1, 0.1, 0.1]);
        assert!(0.9 - pulled_bright[0] > 0.1 - pulled_dark[0] + 0.01);
    }

    #[test]
    fn built_in_looks_exist_under_original_and_camel_case_names() {
        for name in builtin_look_names() {
            assert!(is_builtin_look(name), "{name}");
        }
        for alias in ["filmPrint", "goldenHour", "bleachBypass", "pastel"] {
            assert!(is_builtin_look(alias), "{alias}");
        }
        assert!(!is_builtin_look("definitely-not-a-look"));
        // Every built-in look moves mid-grey and a skin tone somewhere visible.
        let sample = [0.55, 0.35, 0.25];
        for name in builtin_look_names() {
            let graded = frame_pixel(
                &GradeParams {
                    look: Some((*name).to_string()),
                    ..GradeParams::default()
                },
                sample,
            );
            let delta: f32 = (0..3).map(|i| (graded[i] - sample[i]).abs()).sum();
            assert!(
                delta > 0.005,
                "look {name} should change pixels, delta {delta}"
            );
        }
    }

    #[test]
    fn look_intensity_mixes_between_identity_and_full_look() {
        let base = [0.55, 0.35, 0.25];
        let full = frame_pixel(
            &GradeParams {
                look: Some("Mono".into()),
                look_intensity: 1.0,
                ..GradeParams::default()
            },
            base,
        );
        let half = frame_pixel(
            &GradeParams {
                look: Some("Mono".into()),
                look_intensity: 0.5,
                ..GradeParams::default()
            },
            base,
        );
        let none = frame_pixel(
            &GradeParams {
                look: Some("Mono".into()),
                look_intensity: 0.0,
                ..GradeParams::default()
            },
            base,
        );
        assert!((none[0] - base[0]).abs() < 0.01 && (none[2] - base[2]).abs() < 0.01);
        assert!(
            (half[0] - (base[0] + full[0]) / 2.0).abs() < 0.03,
            "{half:?} vs {full:?}"
        );
    }

    #[test]
    fn cube_look_is_used_for_paths_and_mixed_by_intensity() {
        let text = "LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n";
        let lut = CubeLut::parse(text).expect("swap LUT");
        let params = GradeParams {
            look: Some("/tmp/swap.cube".into()),
            look_intensity: 1.0,
            ..GradeParams::default()
        };
        let out = params.apply_rgb([0.2, 0.4, 0.8], Some(&lut));
        assert!((out[0] - 0.8).abs() < 0.01 && (out[2] - 0.2).abs() < 0.01);
        let half = GradeParams {
            look_intensity: 0.5,
            ..params.clone()
        }
        .apply_rgb([0.2, 0.4, 0.8], Some(&lut));
        assert!((half[0] - 0.5).abs() < 0.01 && (half[2] - 0.5).abs() < 0.01);
        // No cube supplied for a path → look skipped, user recipe still zero → unchanged.
        assert_eq!(params.apply_rgb([0.2, 0.4, 0.8], None), [0.2, 0.4, 0.8]);
    }

    #[test]
    fn grade_is_deterministic_across_repeated_application_to_a_frame() {
        // Applying the same grade to two copies yields identical pixels; a
        // second application on a fresh copy of the raw frame is the undo-free
        // path (grading never mutates its parameters).
        let params = GradeParams {
            look: Some("Film print".into()),
            exposure: 0.3,
            contrast: 10.0,
            saturation: 15.0,
            shadows_level: 10.0,
            ..GradeParams::default()
        };
        let mut a = Frame::filled(8, 8, Rgba::new(0.4, 0.5, 0.6, 1.0));
        a.set(3, 4, Rgba::new(0.9, 0.2, 0.1, 1.0));
        let raw = a.clone();
        params.apply_frame(&mut a, None);
        assert_ne!(a, raw);
        // Regrade from the raw copy (what an undo/redo path does) — identical.
        let mut b = raw;
        params.apply_frame(&mut b, None);
        assert_eq!(a, b);
        // Alpha untouched everywhere.
        assert!(a.data.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        // Parameters themselves unchanged (applying is &self).
        assert_eq!(params.shadows_level, 10.0);
    }

    #[test]
    fn baked_grade_approximates_direct_and_skips_neutral() {
        assert!(BakedGrade::bake(&GradeParams::default(), None).is_none());
        let params = GradeParams {
            look: Some("Film print".into()),
            exposure: 0.3,
            contrast: 10.0,
            saturation: 12.0,
            shadows_level: 15.0,
            ..GradeParams::default()
        };
        let baked = BakedGrade::bake(&params, None).expect("baked film print");
        assert_eq!(baked.dimension(), 33);
        for rgb in [
            [0.0, 0.0, 0.0],
            [0.5, 0.5, 0.5],
            [0.55, 0.35, 0.25],
            [0.9, 0.2, 0.1],
            [0.07, 0.81, 0.44],
        ] {
            let direct = params.apply_rgb(rgb, None);
            let fast = baked.sample(rgb);
            for c in 0..3 {
                assert!(
                    (direct[c] - fast[c]).abs() < 0.01,
                    "baked vs direct at {rgb:?}: {direct:?} vs {fast:?}"
                );
            }
        }
        let mut frame = Frame::filled(4, 4, Rgba::new(0.5, 0.5, 0.5, 1.0));
        let before = frame.clone();
        baked.apply_frame(&mut frame);
        assert_ne!(frame, before);
        assert!(frame.data.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn level_offset_matches_original_scale() {
        assert!((level_offset(100.0) - 0.2).abs() < 1e-6);
        assert!((level_offset(-100.0) + 0.2).abs() < 1e-6);
        assert_eq!(level_offset(0.0), 0.0);
        assert!((level_offset(500.0) - 0.2).abs() < 1e-6, "clamped");
    }
}

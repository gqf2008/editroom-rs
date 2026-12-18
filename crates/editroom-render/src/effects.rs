//! Clip effects, ported from the original `Engine/ClipEffects.swift`:
//! green screen (chroma key), mask, film grain, Hue/Saturation + Levels
//! ("adjust") and the drop shadow. The compositor draws them on a clip's own
//! picture in the original's order (`TimelineCompositor.swift:381–425`):
//! colour conversion → green screen → mask → transform → grain → grade →
//! adjust → drop shadow → opacity → blend. Titles have no effects; solids
//! get mask / key / grain / shadow / blend but neither grade nor adjust.
//!
//! Where the original bakes a colour table for the GPU (key 48³, adjust 32³),
//! the CPU applies the same function per pixel (exact, no interpolation), and
//! the adjust table is baked into the same trilinear cube the grade uses so
//! the two-cube chain of the original is kept.

use editroom_project::effects::HueRange;
use editroom_project::{ChromaKey, ClipMask, FilmGrain, HueSaturation, LevelsAdjust, TextShadow};

use crate::color::BakedGrade;
use crate::frame::Frame;

/// The clip effects the compositor draws, named by the `set_effects` /
/// `unsupported_effects` keys of the MCP server so a caller can subtract
/// them from what a clip has stored.
pub const SUPPORTED_EFFECTS: &[&str] = &[
    "mask",
    "green_screen",
    "grain",
    "hue_saturation",
    "levels",
    "drop_shadow",
    "blend",
];

/// The clip effects this renderer draws (see [`SUPPORTED_EFFECTS`]).
pub fn supported_effects() -> &'static [&'static str] {
    SUPPORTED_EFFECTS
}

/// An integral rectangle of the canvas (a fitted picture's extent).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PictureRect {
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
}

// MARK: Hue/Saturation and Levels

/// RGB → HSL (hue in degrees 0…360, saturation and lightness 0…1), the
/// original `ClipEffects.hsl`.
fn hsl(c: [f64; 3]) -> (f64, f64, f64) {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let l = (mx + mn) / 2.0;
    if mx - mn <= 1e-9 {
        return (0.0, 0.0, l);
    }
    let d = mx - mn;
    let s = if l > 0.5 {
        d / (2.0 - mx - mn)
    } else {
        d / (mx + mn)
    };
    let mut h = if mx == c[0] {
        (c[1] - c[2]) / d + if c[1] < c[2] { 6.0 } else { 0.0 }
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    h *= 60.0;
    (h, s, l)
}

/// HSL → RGB, the original `ClipEffects.rgb`.
fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s <= 1e-9 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |t: f64| -> f64 {
        let mut t = t;
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let hh = h / 360.0;
    [f(hh + 1.0 / 3.0), f(hh), f(hh - 1.0 / 3.0)]
}

/// One colour through Hue/Saturation (original `ClipEffects.adjust`):
/// Master for every colour, plus each range for colours near its hue (fully
/// within 15°, fading out by 45°); neighbouring ranges overlap so their
/// shares add up to the whole. `rgb` in 0…1.
pub fn hue_saturation(rgb: [f64; 3], hs: &HueSaturation) -> [f64; 3] {
    let (h, s, l) = hsl(rgb);
    let mut dh = 0.0;
    let mut ds = 0.0;
    let mut dl = 0.0;
    for range in HueRange::ALL {
        let shift = hs.shift(range);
        if shift.is_zero() {
            continue;
        }
        let mut w = 1.0;
        if let Some(centre) = range.hue() {
            let d = ((h - centre + 540.0) % 360.0 - 180.0).abs();
            w = if d <= 15.0 {
                1.0
            } else if d >= 45.0 {
                0.0
            } else {
                1.0 - (d - 15.0) / 30.0
            };
            if w <= 0.0 {
                continue;
            }
        }
        dh += shift.hue * w;
        ds += shift.saturation / 100.0 * w;
        dl += shift.lightness / 100.0 * w;
    }
    let ds = ds.clamp(-1.0, 1.0);
    let dl = dl.clamp(-1.0, 1.0);
    let h = (h + dh + 720.0) % 360.0;
    let s = if ds < 0.0 {
        s * (1.0 + ds)
    } else {
        s + (1.0 - s) * ds
    };
    let l = if dl < 0.0 {
        l * (1.0 + dl)
    } else {
        l + (1.0 - l) * dl
    };
    hsl_to_rgb(h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// One colour through Levels (original `adjustTable`'s `level`): input black
/// and white points, then gamma (`midtones`).
pub fn levels(rgb: [f64; 3], lv: &LevelsAdjust) -> [f64; 3] {
    let lo = lv.black / 255.0;
    let hi = (lo + 1.0 / 255.0).max(lv.white / 255.0);
    let power = 1.0 / lv.gamma();
    let level = |v: f64| ((v - lo) / (hi - lo)).clamp(0.0, 1.0).powf(power);
    [level(rgb[0]), level(rgb[1]), level(rgb[2])]
}

/// Bakes Hue/Saturation then Levels into a 32³ cube (the original
/// `adjustTable`, `adjustDimension = 32`), or `None` when neither changes
/// anything.
pub fn bake_adjust(
    hue_sat: Option<&HueSaturation>,
    levels_adjust: Option<&LevelsAdjust>,
) -> Option<BakedGrade> {
    let hs = hue_sat.filter(|h| h.on && !h.is_neutral());
    let lv = levels_adjust.filter(|l| l.on && !l.is_neutral());
    if hs.is_none() && lv.is_none() {
        return None;
    }
    const N: usize = 32;
    let d = (N - 1) as f64;
    let mut values = vec![0.0f32; N * N * N * 3];
    for b in 0..N {
        for g in 0..N {
            for r in 0..N {
                let mut c = [r as f64 / d, g as f64 / d, b as f64 / d];
                if let Some(hs) = hs {
                    c = hue_saturation(c, hs);
                }
                if let Some(lv) = lv {
                    c = levels(c, lv);
                }
                let index = ((b * N + g) * N + r) * 3;
                values[index] = c[0] as f32;
                values[index + 1] = c[1] as f32;
                values[index + 2] = c[2] as f32;
            }
        }
    }
    BakedGrade::from_cube(N, values)
}

// MARK: Green screen

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    if b <= a {
        return if x >= a { 1.0 } else { 0.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One pixel through the green (or blue) screen (original `ClipEffects.table`):
/// how much of the colour is the screen's (`amount`), and from that how much
/// of the pixel stays (`alpha`) and how much of the screen's tint is taken
/// back out of what's kept. Returns the cleaned colour and the alpha factor.
pub fn chroma_key(rgb: [f64; 3], key: &ChromaKey) -> ([f64; 3], f64) {
    // More threshold takes out more: colours less strongly the screen's go too.
    let low = 0.32 * (1.0 - key.threshold / 100.0) + 0.02;
    let width = 0.01 + key.feather / 100.0 * 0.3;
    let [r, g, b] = rgb;
    let (screen, others) = if key.blue {
        (b, r.max(g))
    } else {
        (g, r.max(b))
    };
    let amount = screen - others;
    let gone = smoothstep(low, low + width, amount);
    let alpha = 1.0 - gone;
    // What's kept loses the screen's tint where it's near the screen's colour.
    let spill = if amount > 0.0 {
        smoothstep(0.0, low + width, amount)
    } else {
        0.0
    };
    let cleaned = screen - (screen - others) * spill;
    let mut out = [r, g, b];
    if key.blue {
        out[2] = cleaned;
    } else {
        out[1] = cleaned;
    }
    (out, alpha)
}

/// Takes the screen's colour out of every pixel of `frame` (straight alpha):
/// the colour is cleaned and the alpha multiplied by how much stays.
pub fn apply_chroma_key(frame: &mut Frame, key: &ChromaKey) {
    for px in frame.data.as_chunks_mut::<4>().0 {
        if px[3] == 0 {
            continue;
        }
        let rgb = [
            f64::from(px[2]) / 255.0,
            f64::from(px[1]) / 255.0,
            f64::from(px[0]) / 255.0,
        ];
        let (out, alpha) = chroma_key(rgb, key);
        px[2] = quantize(out[0] as f32);
        px[1] = quantize(out[1] as f32);
        px[0] = quantize(out[2] as f32);
        px[3] = ((f64::from(px[3]) / 255.0) * alpha * 255.0 + 0.5) as u8;
    }
}

// MARK: Mask

/// Signed distance from a point to a rounded rectangle of half size
/// `(half_w, half_h)` and corner radius `radius` (negative inside).
fn rounded_rect_distance(px: f32, py: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let qx = px.abs() - (half_w - radius);
    let qy = py.abs() - (half_h - radius);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    outside + inside - radius
}

/// The mask's coverage for every canvas pixel (1 = the picture stays, 0 =
/// cut), the original `ClipEffects.shape`: a rounded rectangle of
/// `mask.width × mask.height` of the canvas centred on `(mask.x, mask.y)`
/// (y down), rotated clockwise by `mask.rotation`, inverted when
/// `keep_outside`, kept only where the picture is (`picture`, the fitted
/// picture's extent; `None` is the whole canvas), and softened by an inward
/// feather of `mask.feather` 1080-relative pixels (eroded by the feather,
/// then blurred by half of it, so the fade sits inside the edge).
pub fn mask_coverage(
    mask: &ClipMask,
    canvas_width: u32,
    canvas_height: u32,
    picture: Option<PictureRect>,
) -> Vec<f32> {
    let cw = canvas_width as f32;
    let ch = canvas_height as f32;
    let w = (mask.width as f32 * cw).max(1.0);
    let h = (mask.height as f32 * ch).max(1.0);
    let cx = mask.x as f32 * cw;
    let cy = mask.y as f32 * ch;
    let radius = w.min(h) / 2.0 * (mask.corners as f32 / 100.0).clamp(0.0, 1.0);
    // Clockwise in the y-down canvas (the original rotates by -rotation in
    // Core Image's y-up space).
    let theta = (mask.rotation as f32).to_radians();
    let (sin_t, cos_t) = theta.sin_cos();
    let (half_w, half_h) = (w / 2.0, h / 2.0);
    let mut coverage = vec![0.0f32; canvas_width as usize * canvas_height as usize];
    for y in 0..canvas_height {
        for x in 0..canvas_width {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            // Inverse rotation of the canvas point into the shape's frame.
            let lx = dx * cos_t + dy * sin_t;
            let ly = -dx * sin_t + dy * cos_t;
            let distance = rounded_rect_distance(lx, ly, half_w, half_h, radius);
            coverage[y as usize * canvas_width as usize + x as usize] =
                (0.5 - distance).clamp(0.0, 1.0);
        }
    }
    if mask.keep_outside {
        for value in &mut coverage {
            *value = 1.0 - *value;
        }
    }
    // Only where there's picture: the footage's own edges are edges too.
    if let Some(picture) = picture {
        let x0 = picture.x.max(0);
        let y0 = picture.y.max(0);
        let x1 = (picture.x + picture.width as i64).min(canvas_width as i64);
        let y1 = (picture.y + picture.height as i64).min(canvas_height as i64);
        for y in 0..canvas_height as i64 {
            for x in 0..canvas_width as i64 {
                if x < x0 || y < y0 || x >= x1 || y >= y1 {
                    coverage[y as usize * canvas_width as usize + x as usize] = 0.0;
                }
            }
        }
    }
    let soft = mask.feather as f32 * canvas_height as f32 / 1080.0;
    if soft > 0.5 {
        // Shrunk by the feather, then softened by it: the fade sits inside
        // the edge (the frame's own edge isn't one), so both filters extend
        // the frame's edge values outward.
        coverage = erode(
            &coverage,
            canvas_width as usize,
            canvas_height as usize,
            soft.round().max(1.0) as usize,
        );
        coverage = gaussian_blur(
            &coverage,
            canvas_width as usize,
            canvas_height as usize,
            soft / 2.0,
        );
    }
    coverage
}

/// Multiplies every pixel's alpha of `frame` by the mask coverage (same
/// canvas size).
pub fn apply_mask(frame: &mut Frame, coverage: &[f32]) {
    for (px, value) in frame.data.as_chunks_mut::<4>().0.iter_mut().zip(coverage) {
        if *value >= 1.0 || px[3] == 0 {
            continue;
        }
        if *value <= 0.0 {
            px[3] = 0;
            continue;
        }
        px[3] = ((f32::from(px[3]) / 255.0) * value * 255.0 + 0.5) as u8;
    }
}

// MARK: Grain

/// SplitMix64's finisher (the original `ClipEffects.scramble`): every bit of
/// the result depends on every bit of `x`.
fn scramble(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A uniform value in 0…1 for one noise cell, channel and frame.
#[inline]
fn cell_value(cell_x: i64, cell_y: i64, channel: u64, seed: u64) -> f32 {
    let mixed = (cell_x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (cell_y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ channel.wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ scramble(seed);
    (mixed >> 40) as f32 * (1.0 / 16_777_216.0)
}

/// One layer of grain noise: for each colour channel, a value-noise field of
/// one random value per `cell`-pixel grain, taken from its own place in the
/// noise (offset and turned by an angle that depend on the frame index and
/// the layer's salt) and smoothed between the cells, so the grains are soft
/// clumps rather than single pixels. A new pattern every frame, the same one
/// for the same frame (the viewer and the export agree).
struct GrainLayer {
    cell: f32,
    /// `(cos, sin, offset_x, offset_y)` per channel.
    places: [(f32, f32, f32, f32); 3],
    seed: u64,
}

impl GrainLayer {
    fn new(cell: f32, salt: u64, frame_index: u64) -> GrainLayer {
        let mut places = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 3];
        for (i, place) in places.iter_mut().enumerate() {
            let r = scramble(
                scramble(frame_index)
                    ^ salt.wrapping_add((i as u64).wrapping_mul(0x632B_E59B_D9B4_E019)),
            );
            let offset_x = (r % 4096) as f32;
            let offset_y = ((r >> 32) % 4096) as f32;
            let angle = ((r >> 12) & 0xFFFF) as f32 / 65536.0 * std::f32::consts::TAU;
            let (sin_a, cos_a) = angle.sin_cos();
            *place = (cos_a, sin_a, offset_x, offset_y);
        }
        GrainLayer {
            cell,
            places,
            seed: frame_index.wrapping_add(salt),
        }
    }

    /// The three channels' noise at continuous pixel coordinates.
    #[inline]
    fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for (channel, &(cos_a, sin_a, offset_x, offset_y)) in self.places.iter().enumerate() {
            // Turned to its own angle, then scaled so one cell is one grain.
            let rx = (x * cos_a - y * sin_a) / self.cell + offset_x;
            let ry = (x * sin_a + y * cos_a) / self.cell + offset_y;
            let ix = rx.floor();
            let iy = ry.floor();
            let fx = rx - ix;
            let fy = ry - iy;
            // Smoothstep between the cells (a blurred one-value-per-cell noise).
            let fx = fx * fx * (3.0 - 2.0 * fx);
            let fy = fy * fy * (3.0 - 2.0 * fy);
            let ix = ix as i64;
            let iy = iy as i64;
            let channel = channel as u64;
            let v00 = cell_value(ix, iy, channel, self.seed);
            let v10 = cell_value(ix + 1, iy, channel, self.seed);
            let v01 = cell_value(ix, iy + 1, channel, self.seed);
            let v11 = cell_value(ix + 1, iy + 1, channel, self.seed);
            let top = v00 + (v10 - v00) * fx;
            let bottom = v01 + (v11 - v01) * fx;
            out[channel as usize] = top + (bottom - top) * fy;
        }
        out
    }
}

/// How much of the grain shows, from the brightness of the encoded pixel:
/// `(0.3 + 0.7·4y(1 − y)) · (1 − 0.25y)` as a polynomial — full in the
/// midtones, about a third in deep shadows and a quarter in highlights,
/// never none.
#[inline]
fn grain_weight(luma: f32) -> f32 {
    0.3 + 2.725 * luma - 3.5 * luma * luma + 0.7 * luma * luma * luma
}

/// Adds film grain to every visible pixel of `frame` (the placed clip image,
/// straight alpha, gamma-encoded), the original `ClipEffects.grain`:
/// luma noise (signed, from the difference of two channels) mixed from a
/// fine and a coarser layer by `roughness`, plus a softer layer of colour
/// noise (`chroma`) that changes hue, not brightness; added to the picture
/// weighted by its brightness. Sizes are for a 1080-pixel-tall canvas.
pub fn apply_grain(frame: &mut Frame, grain: &FilmGrain, t: f64, canvas_height: u32) {
    if !grain.on {
        return;
    }
    let amount = (grain.amount / 100.0).clamp(0.0, 1.0);
    if amount <= 0.0 || !amount.is_finite() {
        return;
    }
    let k = canvas_height as f64 / 1080.0;
    // Grain size in pixels: 0.8 (Size 0) to 1.6 (Size 100), softened so even
    // the smallest is a clump of pixels; on a smaller canvas it is kept a
    // pixel across and made fainter instead.
    let exact = (0.8 + (grain.size / 100.0).clamp(0.0, 1.0) * 0.8) * k;
    let cell = exact.max(1.0) as f32;
    let rough = (grain.roughness / 100.0).clamp(0.0, 1.0);
    let chroma = (grain.colour() / 100.0).clamp(0.0, 1.0);
    // Which frame this is, for where in the noise its pattern comes from.
    let frame_index = (t * 60.0).floor().max(0.0) as u64;
    // Mixing two layers lowers the noise's spread; that's made up. Then it
    // is scaled so Amount 50 is about as strong as fine cinematic grain.
    let even = 1.0
        / ((1.0 - rough) * (1.0 - rough) + rough * rough)
            .sqrt()
            .max(0.5);
    let g = (even * amount * 0.26 * exact.min(1.0)) as f32;
    let fine = GrainLayer::new(cell, 0, frame_index);
    let coarse = (rough > 0.0).then(|| GrainLayer::new(cell * 1.8, 0x5151, frame_index));
    let dye = (chroma > 0.0).then(|| GrainLayer::new(cell, 0x3131, frame_index));
    let c = (chroma * f64::from(g) * 0.8) as f32;
    let rough = rough as f32;
    let width = frame.width as usize;
    let height = frame.height as usize;
    let pixels = frame.data.as_chunks_mut::<4>().0;
    for y in 0..height {
        for x in 0..width {
            let px = &mut pixels[y * width + x];
            if px[3] == 0 {
                continue;
            }
            let fine = fine.sample(x as f32, y as f32);
            let mixed = match &coarse {
                Some(coarse) => {
                    let coarse = coarse.sample(x as f32, y as f32);
                    [
                        fine[0] * rough + coarse[0] * (1.0 - rough),
                        fine[1] * rough + coarse[1] * (1.0 - rough),
                        fine[2] * rough + coarse[2] * (1.0 - rough),
                    ]
                }
                None => fine,
            };
            // Signed noise: each output channel g·(noise₀ − noise₁).
            let luma_noise = g * (mixed[0] - mixed[1]);
            let mut noise = [luma_noise, luma_noise, luma_noise];
            if let Some(dye) = &dye {
                // Each channel up or down against the next: colour without
                // changing the brightness.
                let dye = dye.sample(x as f32, y as f32);
                noise[0] += c * (dye[0] - dye[1]);
                noise[1] += c * (dye[1] - dye[2]);
                noise[2] += c * (dye[2] - dye[0]);
            }
            let b = f32::from(px[0]) * (1.0 / 255.0);
            let g_channel = f32::from(px[1]) * (1.0 / 255.0);
            let r = f32::from(px[2]) * (1.0 / 255.0);
            let weight = grain_weight(0.2126 * r + 0.7152 * g_channel + 0.0722 * b);
            px[0] = quantize(b + noise[0] * weight);
            px[1] = quantize(g_channel + noise[1] * weight);
            px[2] = quantize(r + noise[2] * weight);
        }
    }
}

// MARK: Drop shadow

/// The picture over its own soft shadow, the shape of what's showing of it
/// (a masked or keyed clip's shadow follows what's left): the shadow is the
/// picture's alpha, blurred by `shadow.blur` (Gaussian, `blur·k/2`), moved by
/// `shadow.distance` towards `shadow.angle` and drawn in `shadow.color` at
/// `shadow.opacity`. Sizes are in points of a 1080-pixel-tall frame (`k`
/// scales them).
pub fn apply_drop_shadow(image: &Frame, shadow: &TextShadow, k: f32) -> Frame {
    let (width, height) = (image.width as usize, image.height as usize);
    let mut alpha = vec![0.0f32; width * height];
    for (value, px) in alpha.iter_mut().zip(image.data.as_chunks::<4>().0) {
        *value = f32::from(px[3]) / 255.0;
    }
    let sigma = shadow.blur as f32 * k / 2.0;
    let blurred = if sigma > 0.0 && sigma.is_finite() {
        blurred_with_downscale(&alpha, width, height, sigma)
    } else {
        alpha
    };
    // The original's offset is in y-up points (straight down by default).
    let (offset_x, offset_up) = shadow.offset(f64::from(k));
    let (dx, dy) = (offset_x.round() as i64, -(offset_up.round() as i64));
    let opacity = (shadow.opacity as f32).clamp(0.0, 1.0);
    let mut out = Frame {
        width: image.width,
        height: image.height,
        data: vec![0; image.data.len()],
    };
    let image_pixels = image.data.as_chunks::<4>().0;
    let out_pixels = out.data.as_chunks_mut::<4>().0;
    let shade = shadow.color;
    let (shade_r, shade_g, shade_b) = (shade.r as f32, shade.g as f32, shade.b as f32);
    for y in 0..height as i64 {
        for x in 0..width as i64 {
            let index = (y * width as i64 + x) as usize;
            let (sx, sy) = (x - dx, y - dy);
            let shade_alpha = if sx >= 0 && sy >= 0 && sx < width as i64 && sy < height as i64 {
                blurred[sy as usize * width + sx as usize] * opacity
            } else {
                0.0
            };
            let image_px = &image_pixels[index];
            let image_a = f32::from(image_px[3]) * (1.0 / 255.0);
            let out_a = image_a + shade_alpha * (1.0 - image_a);
            if out_a <= 0.0 {
                continue;
            }
            // The picture over its shadow, straight alpha.
            let under = 1.0 - image_a;
            let channel = |shade: f32, image: u8| -> u8 {
                quantize(
                    (shade * shade_alpha * under + f32::from(image) * (1.0 / 255.0) * image_a)
                        / out_a,
                )
            };
            let out_px = &mut out_pixels[index];
            out_px[0] = channel(shade_b, image_px[0]);
            out_px[1] = channel(shade_g, image_px[1]);
            out_px[2] = channel(shade_r, image_px[2]);
            out_px[3] = quantize(out_a);
        }
    }
    out
}

/// A large blur is done on a 2× or 4× smaller copy (visually identical, as
/// the original does on the GPU): box-downscale, blur by `sigma·ds`, then
/// bilinear upscale.
fn blurred_with_downscale(mask: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    let ds = if sigma > 8.0 {
        0.25f32
    } else if sigma > 3.0 {
        0.5
    } else {
        1.0
    };
    if ds >= 1.0 {
        return gaussian_blur(mask, width, height, sigma);
    }
    let factor = (1.0 / ds) as usize;
    let small_width = (width / factor).max(1);
    let small_height = (height / factor).max(1);
    let mut small = vec![0.0f32; small_width * small_height];
    for y in 0..small_height {
        for x in 0..small_width {
            let mut sum = 0.0f32;
            let mut count = 0u32;
            for dy in 0..factor {
                for dx in 0..factor {
                    let (sx, sy) = (x * factor + dx, y * factor + dy);
                    if sx < width && sy < height {
                        sum += mask[sy * width + sx];
                        count += 1;
                    }
                }
            }
            small[y * small_width + x] = sum / count.max(1) as f32;
        }
    }
    let blurred = gaussian_blur(&small, small_width, small_height, sigma * ds);
    let mut out = vec![0.0f32; width * height];
    for y in 0..height {
        for x in 0..width {
            let fx = (x as f32 + 0.5) * ds - 0.5;
            let fy = (y as f32 + 0.5) * ds - 0.5;
            out[y * width + x] = sample_clamped(&blurred, small_width, small_height, fx, fy);
        }
    }
    out
}

#[inline]
fn sample_clamped(mask: &[f32], width: usize, height: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (width - 1) as f32);
    let y = y.clamp(0.0, (height - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let top = mask[y0 * width + x0] * (1.0 - fx) + mask[y0 * width + x1] * fx;
    let bottom = mask[y1 * width + x0] * (1.0 - fx) + mask[y1 * width + x1] * fx;
    top * (1.0 - fy) + bottom * fy
}

/// Gaussian blur of a one-channel mask (separable; kernel radius ⌈3σ⌉; the
/// frame's edge values extend outward).
pub fn gaussian_blur(mask: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.0 || width == 0 || height == 0 || mask.len() != width * height {
        return mask.to_vec();
    }
    let radius = (sigma * 3.0).ceil().max(1.0) as usize;
    let mut kernel = vec![0.0f32; radius + 1];
    let mut sum = 0.0f32;
    for (i, value) in kernel.iter_mut().enumerate() {
        let x = i as f32 / sigma;
        *value = (-0.5 * x * x).exp();
        sum += if i == 0 { *value } else { 2.0 * *value };
    }
    for value in &mut kernel {
        *value /= sum;
    }
    let horizontal = |src: &[f32], dst: &mut [f32]| {
        for y in 0..height {
            let row = y * width;
            for x in 0..width {
                let mut acc = kernel[0] * src[row + x];
                for (i, weight) in kernel.iter().enumerate().skip(1) {
                    let left = (x as i64 - i as i64).max(0) as usize;
                    let right = (x + i).min(width - 1);
                    acc += *weight * (src[row + left] + src[row + right]);
                }
                dst[row + x] = acc;
            }
        }
    };
    let mut tmp = vec![0.0f32; mask.len()];
    horizontal(mask, &mut tmp);
    let mut out = vec![0.0f32; mask.len()];
    for y in 0..height {
        for x in 0..width {
            let mut acc = kernel[0] * tmp[y * width + x];
            for (i, weight) in kernel.iter().enumerate().skip(1) {
                let up = (y as i64 - i as i64).max(0) as usize;
                let down = (y + i).min(height - 1);
                acc += *weight * (tmp[up * width + x] + tmp[down * width + x]);
            }
            out[y * width + x] = acc;
        }
    }
    out
}

/// Erodes a one-channel mask by a square of `radius` (minimum filter, the
/// original's `CIMorphologyMinimum`); the frame's edge values extend outward.
fn erode(mask: &[f32], width: usize, height: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || width == 0 || height == 0 || mask.len() != width * height {
        return mask.to_vec();
    }
    let mut tmp = vec![0.0f32; mask.len()];
    let mut out = vec![0.0f32; mask.len()];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let lo = x.saturating_sub(radius);
            let hi = (x + radius).min(width - 1);
            tmp[row + x] = mask[row + lo..=row + hi]
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min);
        }
    }
    for y in 0..height {
        let lo = y.saturating_sub(radius);
        let hi = (y + radius).min(height - 1);
        for x in 0..width {
            out[y * width + x] = (lo..=hi)
                .map(|yy| tmp[yy * width + x])
                .fold(f32::INFINITY, f32::min);
        }
    }
    out
}

/// A 0…1 channel value to a byte (round to nearest, clamped).
fn quantize(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::effects::{HueRange, HueShift};

    fn hue(range: HueRange, hue: f64, saturation: f64, lightness: f64) -> HueSaturation {
        let mut shifts = std::collections::BTreeMap::new();
        shifts.insert(
            range,
            HueShift {
                hue,
                saturation,
                lightness,
            },
        );
        HueSaturation {
            on: true,
            shifts,
            other: std::collections::BTreeMap::new(),
        }
    }

    fn mask_of(x: f64, y: f64, width: f64, height: f64) -> ClipMask {
        ClipMask {
            on: true,
            x,
            y,
            width,
            height,
            ..ClipMask::default()
        }
    }

    fn close(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn supported_effects_names_the_mcp_effect_keys() {
        assert_eq!(
            supported_effects(),
            &[
                "mask",
                "green_screen",
                "grain",
                "hue_saturation",
                "levels",
                "drop_shadow",
                "blend"
            ]
        );
    }

    #[test]
    fn hue_saturation_master_shift_turns_red_through_every_primary() {
        let red = [1.0, 0.0, 0.0];
        // A 120° turn takes red to green; a 240° turn takes it to blue.
        let green = hue_saturation(red, &hue(HueRange::Master, 120.0, 0.0, 0.0));
        assert!(
            green[1] > 0.99 && green[0] < 0.01 && green[2] < 0.01,
            "{green:?}"
        );
        let blue = hue_saturation(red, &hue(HueRange::Master, 240.0, 0.0, 0.0));
        assert!(
            blue[2] > 0.99 && blue[0] < 0.01 && blue[1] < 0.01,
            "{blue:?}"
        );
        // Three 120° turns are back at red.
        let back = hue_saturation(green, &hue(HueRange::Master, 240.0, 0.0, 0.0));
        assert!(
            back[0] > 0.99 && back[1] < 0.01 && back[2] < 0.01,
            "{back:?}"
        );
        // A neutral table leaves the colour alone.
        let same = hue_saturation(red, &HueSaturation::default());
        assert_eq!(same, red);
    }

    #[test]
    fn hue_saturation_saturation_and_lightness_scale_from_the_ends() {
        let half = [0.6, 0.2, 0.2];
        let desaturated = hue_saturation(half, &hue(HueRange::Master, 0.0, -100.0, 0.0));
        let spread = desaturated.iter().cloned().fold(f64::MIN, f64::max)
            - desaturated.iter().cloned().fold(f64::MAX, f64::min);
        assert!(spread < 1e-9, "−100 saturation is grey: {desaturated:?}");
        // Lightness +100 on a mid tone doubles the distance to white (l = 0.4 → 0.7).
        let lifted = hue_saturation(half, &hue(HueRange::Master, 0.0, 0.0, 100.0));
        let (_, _, l0) = hsl(half);
        let (_, _, l1) = hsl(lifted);
        assert!(close(l1, l0 + (1.0 - l0), 1e-9), "{l0} -> {l1}");
        let dropped = hue_saturation(half, &hue(HueRange::Master, 0.0, 0.0, -100.0));
        assert_eq!(dropped, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn hue_saturation_ranges_hit_their_own_hue_and_neighbours_add_up() {
        let reds = hue(HueRange::Reds, 120.0, 0.0, 0.0);
        // A reddish colour is inside Reds: +120° turns it green; pure green
        // (120° away, outside the range's falloff) is not touched.
        let turned = hue_saturation([0.8, 0.2, 0.2], &reds);
        assert!(turned[1] > turned[2] && turned[1] > 0.5, "{turned:?}");
        let green = hue_saturation([0.2, 0.8, 0.2], &reds);
        assert!(
            green
                .iter()
                .zip([0.2, 0.8, 0.2])
                .all(|(a, b)| close(*a, b, 1e-12)),
            "green is outside the Reds range: {green:?}"
        );
        // Orange (30°) sits between Reds and Yellows: half of each.
        let mut both = hue(HueRange::Reds, 0.0, -50.0, 0.0);
        both.shifts.insert(
            HueRange::Yellows,
            HueShift {
                hue: 0.0,
                saturation: -50.0,
                lightness: 0.0,
            },
        );
        let orange = [0.8, 0.4667, 0.1333];
        let (h0, s0, _) = hsl(orange);
        assert!(close(h0, 30.0, 0.1), "hue {h0}");
        let one = hue_saturation(orange, &hue(HueRange::Reds, 0.0, -50.0, 0.0));
        let (_, s1, _) = hsl(one);
        assert!(close(s1, s0 * 0.75, 1e-3), "half weight: {s0} -> {s1}");
        let both_done = hue_saturation(orange, &both);
        let (_, s2, _) = hsl(both_done);
        assert!(
            close(s2, s0 * 0.5, 1e-3),
            "both halves add to −50: {s0} -> {s2}"
        );
    }

    #[test]
    fn levels_stretch_black_white_and_apply_gamma() {
        let mut lv = LevelsAdjust {
            on: true,
            black: 64.0,
            white: 192.0,
            midtones: None,
            other: std::collections::BTreeMap::new(),
        };
        let out = levels([64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0], &lv);
        assert_eq!(out, [0.0, 0.5, 1.0]);
        // Midtones (gamma) 2 is power 1/2: the normalised 0.5 becomes ~0.704.
        lv.midtones = Some(2.0);
        let out = levels([0.0, 0.5, 1.0], &lv);
        let lo: f64 = 64.0 / 255.0;
        let hi: f64 = 192.0 / 255.0;
        let expected: f64 = ((0.5 - lo) / (hi - lo)).sqrt();
        assert!(close(out[1], expected, 1e-12), "{out:?} vs {expected}");
        // Neutral levels are the identity.
        let neutral = LevelsAdjust::default();
        assert_eq!(levels([0.25, 0.5, 0.75], &neutral), [0.25, 0.5, 0.75]);
    }

    #[test]
    fn baked_adjust_cube_matches_the_direct_math_on_its_grid() {
        let hs = hue(HueRange::Master, 40.0, -20.0, 10.0);
        let lv = LevelsAdjust {
            on: true,
            black: 20.0,
            white: 240.0,
            midtones: Some(1.4),
            other: std::collections::BTreeMap::new(),
        };
        let cube = bake_adjust(Some(&hs), Some(&lv)).expect("non-neutral adjust bakes");
        assert_eq!(cube.dimension(), 32);
        for i in [0usize, 7, 16, 31] {
            let v = i as f64 / 31.0;
            // The cube stores f32 values; feed the direct maths the same
            // f32-rounded inputs the sample is taken at.
            let (rf, gf, bf) = (v as f32, (1.0 - v) as f32, v as f32);
            let direct = levels(hue_saturation([rf as f64, gf as f64, bf as f64], &hs), &lv);
            let sampled = cube.sample([rf, gf, bf]);
            for c in 0..3 {
                assert!(
                    close(f64::from(sampled[c]), direct[c], 1e-5),
                    "grid point {i} channel {c}: {} vs {direct:?}",
                    sampled[c]
                );
            }
        }
        assert!(bake_adjust(None, None).is_none());
        assert!(bake_adjust(Some(&HueSaturation::default()), None).is_none());
        let off = HueSaturation {
            on: false,
            ..hue(HueRange::Master, 90.0, 0.0, 0.0)
        };
        assert!(
            bake_adjust(Some(&off), None).is_none(),
            "switched off is dropped"
        );
    }

    #[test]
    fn chroma_key_takes_out_the_screen_and_cleans_spill() {
        let key = ChromaKey::default();
        // threshold 40 → low 0.212, width 0.04.
        let (rgb, alpha) = chroma_key([0.0, 1.0, 0.0], &key);
        assert_eq!(alpha, 0.0, "pure green goes");
        assert_eq!(rgb, [0.0, 0.0, 0.0], "and is cleaned to the others");
        let (_, alpha) = chroma_key([0.5, 0.5, 0.5], &key);
        assert_eq!(alpha, 1.0, "grey stays");
        // Just inside the ramp: partial alpha.
        let (_, alpha) = chroma_key([0.2, 0.43, 0.2], &key);
        assert!(
            alpha > 0.0 && alpha < 1.0,
            "amount 0.23 is inside 0.212..0.252: {alpha}"
        );
        // A kept colour near the screen loses part of its green tint.
        let (rgb, alpha) = chroma_key([0.5, 0.6, 0.5], &key);
        assert_eq!(alpha, 1.0);
        assert!(rgb[1] < 0.6 && rgb[1] > 0.5, "spill cleaned: {rgb:?}");
        assert_eq!((rgb[0], rgb[2]), (0.5, 0.5));
        // A blue screen keys blue instead.
        let blue_key = ChromaKey {
            blue: true,
            ..ChromaKey::default()
        };
        assert_eq!(chroma_key([0.0, 1.0, 0.0], &blue_key).1, 1.0);
        assert_eq!(chroma_key([0.0, 0.0, 1.0], &blue_key).1, 0.0);
        // More threshold takes out weaker greens too.
        let hard = ChromaKey {
            threshold: 100.0,
            ..ChromaKey::default()
        };
        assert_eq!(chroma_key([0.4, 0.6, 0.4], &hard).1, 0.0);
        assert_eq!(chroma_key([0.4, 0.6, 0.4], &key).1, 1.0);
    }

    #[test]
    fn chroma_key_pass_makes_screen_pixels_transparent_and_keeps_the_rest() {
        let mut frame = Frame::filled(4, 1, crate::frame::Rgba::new(0.0, 0.0, 1.0, 1.0));
        frame.set(0, 0, crate::frame::Rgba::new(0.0, 1.0, 0.0, 1.0));
        frame.set(1, 0, crate::frame::Rgba::new(1.0, 0.0, 0.0, 0.5));
        apply_chroma_key(&mut frame, &ChromaKey::default());
        assert_eq!(frame.get(0, 0).a, 0.0, "green is cut");
        let red = frame.get(1, 0);
        assert!(
            close(f64::from(red.a), 0.5, 1.01 / 255.0),
            "input alpha kept: {red:?}"
        );
        assert!(red.r > 0.98, "{red:?}");
        assert_eq!(frame.get(2, 0).a, 1.0);
    }

    #[test]
    fn mask_coverage_keeps_the_shape_and_cuts_the_rest() {
        let coverage = mask_coverage(&mask_of(0.5, 0.5, 0.5, 0.5), 100, 100, None);
        let at = |x: usize, y: usize| coverage[y * 100 + x];
        assert_eq!(at(50, 50), 1.0);
        assert_eq!(at(30, 70), 1.0, "inside the middle 50x50");
        assert_eq!(at(20, 50), 0.0, "outside");
        assert_eq!(at(80, 50), 0.0);
        assert_eq!(at(50, 10), 0.0);
        // Hard edge at the integral boundary (no feather).
        assert_eq!(at(24, 50), 0.0);
        assert_eq!(at(25, 50), 1.0);
        assert_eq!(at(74, 50), 1.0);
        assert_eq!(at(75, 50), 0.0);
        // keepOutside inverts it.
        let outside = mask_coverage(
            &ClipMask {
                keep_outside: true,
                ..mask_of(0.5, 0.5, 0.5, 0.5)
            },
            100,
            100,
            None,
        );
        assert_eq!(outside[50 * 100 + 50], 0.0);
        assert_eq!(outside[50 * 100 + 10], 1.0);
    }

    #[test]
    fn mask_coverage_rounds_corners_and_rotates() {
        let rounded = mask_coverage(
            &ClipMask {
                corners: 100.0,
                ..mask_of(0.5, 0.5, 0.5, 0.5)
            },
            100,
            100,
            None,
        );
        assert_eq!(
            rounded[26 * 100 + 26],
            0.0,
            "the corner is cut by the radius"
        );
        assert_eq!(rounded[50 * 100 + 50], 1.0);
        assert!(rounded[50 * 100 + 26] > 0.5, "the middle of a side stays");
        // A wide mask turned 90° is a tall one.
        let turned = mask_coverage(&mask_of(0.5, 0.5, 0.8, 0.2), 100, 100, None);
        assert_eq!(turned[50 * 100 + 85], 1.0);
        assert_eq!(turned[50 * 100 + 50], 1.0);
        assert_eq!(turned[35 * 100 + 50], 0.0);
        let rotated = mask_coverage(
            &ClipMask {
                rotation: 90.0,
                ..mask_of(0.5, 0.5, 0.8, 0.2)
            },
            100,
            100,
            None,
        );
        assert_eq!(rotated[15 * 100 + 50], 1.0, "now tall");
        assert_eq!(rotated[85 * 100 + 50], 1.0);
        assert_eq!(rotated[50 * 100 + 85], 0.0, "and no longer wide");
        assert_eq!(rotated[50 * 100 + 50], 1.0);
    }

    #[test]
    fn mask_feather_fades_inward_and_the_picture_bounds_are_edges_too() {
        let feather = mask_coverage(
            &ClipMask {
                feather: 54.0,
                ..mask_of(0.5, 0.5, 1.0, 0.5)
            },
            100,
            100,
            None,
        );
        // Feather 54 on a 100-px-tall canvas is 5 px: soft = 54 * 100 / 1080.
        assert_eq!(feather[50 * 100 + 50], 1.0, "the middle is untouched");
        let edge = feather[26 * 100 + 50];
        assert!(
            edge > 0.05 && edge < 0.95,
            "the old hard edge is now a fade: {edge}"
        );
        assert!(feather[23 * 100 + 50] < edge, "fading outward");
        assert_eq!(feather[10 * 100 + 50], 0.0);
        // The frame's own edge is not an edge: the mask reaches it unchanged.
        assert!(feather[50 * 100 + 1] > 0.99, "{}", feather[50 * 100 + 1]);
        // A letterboxed picture ends where its own pixels do.
        let picture = PictureRect {
            x: 0,
            y: 20,
            width: 100,
            height: 60,
        };
        let bounded = mask_coverage(
            &ClipMask {
                feather: 54.0,
                ..mask_of(0.5, 0.5, 1.0, 1.0)
            },
            100,
            100,
            Some(picture),
        );
        assert_eq!(bounded[10 * 100 + 50], 0.0, "no picture, no mask");
        assert!(
            bounded[21 * 100 + 50] < bounded[24 * 100 + 50],
            "fades in from the picture's edge"
        );
        assert!(bounded[50 * 100 + 1] > 0.99, "the frame's edge stays full");
    }

    #[test]
    fn mask_pass_multiplies_alpha_and_skips_full_coverage() {
        let mut frame = Frame::filled(2, 1, crate::frame::Rgba::WHITE);
        apply_mask(&mut frame, &[1.0, 0.5]);
        assert_eq!(frame.get(0, 0).a, 1.0);
        assert!(close(f64::from(frame.get(1, 0).a), 0.5, 0.01));
        let before = frame.clone();
        apply_mask(&mut frame, &[1.0, 1.0]);
        assert_eq!(frame, before, "full coverage changes nothing");
    }

    fn grey_frame(value: u8) -> Frame {
        let v = f32::from(value) / 255.0;
        Frame::filled(96, 64, crate::frame::Rgba::new(v, v, v, 1.0))
    }

    fn grain_of(amount: f64, size: f64, roughness: f64, chroma: Option<f64>) -> FilmGrain {
        FilmGrain {
            on: true,
            amount,
            size,
            roughness,
            chroma,
            other: std::collections::BTreeMap::new(),
        }
    }

    fn stats(frame: &Frame) -> (f64, f64) {
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        let mut n = 0u64;
        for px in frame.data.as_chunks::<4>().0 {
            let v = f64::from(px[1]);
            sum += v;
            sum_sq += v * v;
            n += 1;
        }
        let mean = sum / n as f64;
        (mean, (sum_sq / n as f64 - mean * mean).max(0.0).sqrt())
    }

    #[test]
    fn grain_is_the_same_for_the_same_frame_and_new_for_the_next() {
        let grain = grain_of(50.0, 30.0, 10.0, Some(10.0));
        let mut a = grey_frame(128);
        let mut b = grey_frame(128);
        apply_grain(&mut a, &grain, 1.0, 1080);
        apply_grain(&mut b, &grain, 1.0 + 1.0 / 120.0, 1080);
        assert_eq!(a, b, "the same 60 Hz frame index gives the same pattern");
        let mut c = grey_frame(128);
        apply_grain(&mut c, &grain, 1.0 + 1.0 / 60.0, 1080);
        assert_ne!(a, c, "the next frame gets a new pattern");
        let (mean, spread) = stats(&a);
        assert!(
            close(mean, 128.0, 1.5),
            "brightness stays as it was on average: {mean}"
        );
        assert!(
            spread > 2.0 && spread < 40.0,
            "visible, not obliterated: {spread}"
        );
        // With chroma off the grain is pure luma: a grey frame stays grey.
        let mut luma_only = grey_frame(128);
        apply_grain(
            &mut luma_only,
            &grain_of(50.0, 30.0, 10.0, Some(0.0)),
            1.0,
            1080,
        );
        assert!(
            luma_only
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[0] == px[1] && px[1] == px[2]),
            "luma grain leaves the channels equal on grey"
        );
        // Chroma grain moves hue without changing brightness on average: the
        // three channels' signed sums cancel.
        let mut sum = 0.0f64;
        for px in a.data.as_chunks::<4>().0 {
            sum += f64::from(px[0]) + f64::from(px[1]) + f64::from(px[2]);
        }
        let (mean_grey, _) = stats(&grey_frame(128));
        assert!(
            close(sum / (a.data.len() / 4) as f64, 3.0 * mean_grey, 1.5),
            "colour grain keeps the brightness: {} vs {}",
            sum / (a.data.len() / 4) as f64,
            3.0 * mean_grey
        );
    }

    #[test]
    fn grain_follows_amount_and_brightness_weight() {
        let (_, plain) = stats(&grey_frame(128));
        assert_eq!(plain, 0.0);
        let (_, light) = {
            let mut f = grey_frame(128);
            apply_grain(&mut f, &grain_of(100.0, 30.0, 10.0, None), 0.0, 1080);
            stats(&f)
        };
        let (_, heavy) = {
            let mut f = grey_frame(128);
            apply_grain(&mut f, &grain_of(100.0, 30.0, 60.0, None), 0.0, 1080);
            stats(&f)
        };
        assert!(
            heavy > light * 0.9,
            "roughness keeps the strength up: {light} vs {heavy}"
        );
        // Full in the midtones, about a third in deep shadows.
        let (_, shadows) = {
            let mut f = grey_frame(8);
            apply_grain(&mut f, &grain_of(100.0, 30.0, 10.0, None), 0.0, 1080);
            stats(&f)
        };
        assert!(
            shadows < light * 0.6 && shadows > 0.5,
            "shadows get about a third of the grain: {shadows} vs {light}"
        );
        let mut hidden = grey_frame(128);
        for px in hidden.data.as_chunks_mut::<4>().0 {
            px[3] = 0;
        }
        let before = hidden.clone();
        apply_grain(&mut hidden, &grain_of(100.0, 30.0, 10.0, None), 0.0, 1080);
        assert_eq!(hidden, before, "nothing shows where the clip is not");
        let mut zero = grey_frame(128);
        let before = zero.clone();
        apply_grain(&mut zero, &grain_of(0.0, 30.0, 10.0, None), 0.0, 1080);
        assert_eq!(zero, before, "amount 0 is off");
        let mut off = grey_frame(128);
        let before = off.clone();
        apply_grain(
            &mut off,
            &FilmGrain {
                on: false,
                ..grain_of(50.0, 30.0, 10.0, None)
            },
            0.0,
            1080,
        );
        assert_eq!(off, before, "a switched-off grain is not drawn");
    }

    #[test]
    fn drop_shadow_softens_offsets_and_tints_under_the_picture() {
        let mut image = Frame::transparent(80, 80);
        for y in 30..50 {
            for x in 30..50 {
                image.set(x, y, crate::frame::Rgba::WHITE);
            }
        }
        let shadow = TextShadow {
            on: true,
            color: editroom_project::Rgba::BLACK,
            opacity: 1.0,
            blur: 20.0,
            distance: 10.0,
            angle: None,
            other: std::collections::BTreeMap::new(),
        };
        let out = apply_drop_shadow(&image, &shadow, 1.0);
        let inside = out.get(40, 40);
        assert_eq!((inside.r, inside.a), (1.0, 1.0), "the picture is on top");
        // Straight down by 10: strongest just under the square's bottom edge.
        let below = out.get(40, 52);
        assert!(
            below.a > 0.3 && below.a < 1.0,
            "soft shadow below: {below:?}"
        );
        assert_eq!(
            (below.r, below.g, below.b),
            (0.0, 0.0, 0.0),
            "in the shadow colour"
        );
        assert!(out.get(40, 52).a > out.get(40, 70).a, "fades with distance");
        assert!(
            out.get(40, 52).a > out.get(40, 20).a,
            "and is offset downward"
        );
        assert_eq!(out.get(4, 4).a, 0.0, "far away nothing");
        // An angle sends it sideways instead.
        let sideways = apply_drop_shadow(
            &image,
            &TextShadow {
                angle: Some(90.0),
                blur: 0.0,
                ..shadow.clone()
            },
            1.0,
        );
        assert!(sideways.get(56, 40).a > 0.9, "right by 10");
        assert!(sideways.get(40, 52).a < 0.01, "not down any more");
        // No blur, no distance: the shadow sits exactly under the picture.
        let tight = apply_drop_shadow(
            &image,
            &TextShadow {
                blur: 0.0,
                distance: 0.0,
                ..shadow.clone()
            },
            1.0,
        );
        assert_eq!(tight, image);
    }

    #[test]
    fn gaussian_blur_spreads_a_pulse_and_keeps_its_mass() {
        let mut pulse = vec![0.0f32; 64 * 64];
        pulse[32 * 64 + 32] = 1.0;
        let blurred = gaussian_blur(&pulse, 64, 64, 3.0);
        let mass: f32 = blurred.iter().sum();
        assert!(close(f64::from(mass), 1.0, 1e-3), "mass {mass}");
        assert!(
            blurred[32 * 64 + 32] < 0.1,
            "peak {}",
            blurred[32 * 64 + 32]
        );
        assert!(blurred[32 * 64 + 32] > blurred[32 * 64 + 40]);
        assert_eq!(blurred[0], 0.0, "far field untouched");
        assert_eq!(blurred[32 * 64 + 40], blurred[40 * 64 + 32], "symmetric");
        // A large sigma is blurred on a smaller copy and still keeps its mass.
        let wide = gaussian_blur(&pulse, 64, 64, 0.0);
        assert_eq!(wide, pulse, "sigma 0 is the identity");
    }

    #[test]
    fn large_shadow_blurs_downscale_and_stay_symmetric() {
        // A 128-px block on a 512-px canvas (margins ≥ 3σ): the clamped edge
        // holds almost none of the mass, and the 8-bit result stays visible.
        let mut image = Frame::transparent(512, 512);
        for y in 192..320 {
            for x in 192..320 {
                image.set(x, y, crate::frame::Rgba::WHITE);
            }
        }
        let out = apply_drop_shadow(
            &image,
            &TextShadow {
                blur: 120.0,
                distance: 0.0,
                opacity: 1.0,
                ..TextShadow::default()
            },
            1.0,
        );
        let a = |x: usize, y: usize| f32::from(out.data[(y * 512 + x) * 4 + 3]);
        assert!(a(256, 336) > a(256, 420), "fades outward");
        assert!(
            close(f64::from(a(256, 340)), f64::from(a(340, 256)), 2.0 / 255.0),
            "symmetric"
        );
        assert!(
            a(256, 380) > 0.0,
            "a 60-px sigma reaches beyond the block: {}",
            a(256, 380)
        );
        // The shadow mask keeps its mass (the blur neither gains nor loses
        // alpha), and the composite is the picture over that mask.
        let mut mask = vec![0.0f32; 512 * 512];
        for (value, px) in mask.iter_mut().zip(image.data.as_chunks::<4>().0) {
            *value = f32::from(px[3]) / 255.0;
        }
        let blurred = blurred_with_downscale(&mask, 512, 512, 60.0);
        let mask_mass: f64 = blurred.iter().map(|v| f64::from(*v)).sum();
        assert!(
            close(mask_mass, 128.0 * 128.0, 0.01 * 128.0 * 128.0),
            "the shadow mask keeps its mass: {mask_mass}"
        );
        let expected: f64 = mask
            .iter()
            .zip(&blurred)
            .map(|(image_a, shade)| f64::from(*image_a + *shade * (1.0 - *image_a)))
            .sum();
        let actual: f64 = out
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| f64::from(px[3]) / 255.0)
            .sum();
        // 8-bit rounding: at most half a level per pixel over the canvas.
        assert!(
            close(actual, expected, 512.0),
            "the picture sits over the shadow: {actual} vs {expected}"
        );
    }
}

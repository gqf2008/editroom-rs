//! Procedurally generated pictures for the stub backend: the viewer's frame,
//! the library thumbnails and the filmstrip tiles. They stand in for decoded
//! video frames; `backend::real` will replace them with real ones and nothing
//! above `Backend` changes.
//!
//! Images are generated once and cached (GPUI uploads each `RenderImage` to
//! its own Metal texture), at twice the logical size so they stay crisp on the
//! Mac's 2x display.

use std::sync::{Arc, OnceLock};

use gpui::RenderImage;

/// A generated RGBA8 image wrapped the way GPUI wants it. `RenderImage`'s
/// bytes are uploaded straight into a `BGRA8Unorm` texture, so the red and
/// blue channels swap here — the buffer keeps the `image` crate's layout.
pub fn to_render_image(img: image::RgbaImage) -> Arc<RenderImage> {
    let mut bgra = img;
    for px in bgra.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]))
}

// ---- colour helpers ----------------------------------------------------------

type Rgb = [u8; 3];

fn lerp(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0)).round() as u8
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

/// Deterministic pseudo-random in 0..1 (the mock's `s=(s*9301+49297)%233280`).
fn next_rand(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(9301).wrapping_add(49297);
    (*state % 233280) as f32 / 233280.0
}

// ---- "The Coast": sky, sun, mountains, field, trees --------------------------

const SKY_TOP: Rgb = [127, 147, 165];
const SKY_LOW: Rgb = [176, 188, 196];
const MTN_TOP: Rgb = [110, 124, 134];
const MTN_BOTTOM: Rgb = [60, 70, 76];
const FIELD_TOP: Rgb = [68, 78, 60];
const FIELD_BOTTOM: Rgb = [36, 42, 34];
const TREE: Rgb = [28, 32, 25];
/// Where the field meets the mountains, as a fraction of the height.
const HORIZON: f32 = 0.72;

/// Mountain ridge line: fractions of width → fractions of height. Drawn after
/// the mock's silhouette (redesign-mock.html `.ph1::before` and the big frame).
const RIDGE: [(f32, f32); 10] = [
    (0.0, 0.52),
    (0.10, 0.40),
    (0.20, 0.50),
    (0.345, 0.28),
    (0.48, 0.52),
    (0.60, 0.40),
    (0.70, 0.55),
    (0.83, 0.31),
    (0.92, 0.46),
    (1.0, 0.42),
];

/// Trees: (centre x, top y, base half-width) as fractions.
const TREES: [(f32, f32, f32); 3] = [
    (0.272, 0.42, 0.016),
    (0.305, 0.51, 0.012),
    (0.71, 0.44, 0.015),
];

fn paint_coast(img: &mut image::RgbaImage) {
    paint_coast_frame(img, 0.80, 0.0);
}

/// One frame of the coast shot; `sun_x` and `ridge_shift` vary per frame so a
/// filmstrip reads as footage, not one tile repeated.
fn paint_coast_frame(img: &mut image::RgbaImage, sun_x_frac: f32, ridge_shift: f32) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let horizon_y = (HORIZON * h as f32) as i32;

    // Sky gradient.
    for y in 0..horizon_y {
        let t = y as f32 / horizon_y as f32;
        let c = mix(SKY_TOP, SKY_LOW, t);
        for x in 0..w {
            img.put_pixel(x as u32, y as u32, image::Rgba([c[0], c[1], c[2], 255]));
        }
    }
    // Sun: a bright core with a soft falloff.
    let (sun_x, sun_y) = (sun_x_frac * w as f32, 0.185 * h as f32);
    let core_r = 0.020 * w as f32;
    let glow_r = 0.046 * w as f32;
    for y in (sun_y as i32 - glow_r as i32 - 1)..=(sun_y as i32 + glow_r as i32 + 1) {
        for x in (sun_x as i32 - glow_r as i32 - 1)..=(sun_x as i32 + glow_r as i32 + 1) {
            if x < 0 || y < 0 || x >= w || y >= horizon_y {
                continue;
            }
            let d = ((x as f32 - sun_x).powi(2) + (y as f32 - sun_y).powi(2)).sqrt();
            let a = if d <= core_r {
                1.0
            } else {
                (1.0 - (d - core_r) / (glow_r - core_r))
                    .clamp(0.0, 1.0)
                    .powf(1.6)
            };
            if a > 0.0 {
                let base = img.get_pixel(x as u32, y as u32).0;
                let blended: Rgb = [
                    lerp(base[0], 255, a),
                    lerp(base[1], 248, a),
                    lerp(base[2], 228, a),
                ];
                img.put_pixel(
                    x as u32,
                    y as u32,
                    image::Rgba([blended[0], blended[1], blended[2], 255]),
                );
            }
        }
    }

    // Mountains: one fill under a screen-space gradient, so higher ridges are
    // lighter, like the mock.
    let mtn_top_y = (RIDGE.iter().map(|p| p.1).fold(f32::MAX, f32::min) * h as f32) as i32;
    let ridge_at = |fx: f32| -> f32 {
        let (a, b) = RIDGE
            .iter()
            .zip(RIDGE.iter().skip(1))
            .find(|(p, q)| fx >= p.0 && fx <= q.0)
            .unwrap_or((&RIDGE[0], &RIDGE[1]));
        let t = (fx - a.0) / (b.0 - a.0);
        a.1 + (b.1 - a.1) * t
    };
    for y in mtn_top_y..horizon_y {
        let ty = (y - mtn_top_y) as f32 / (horizon_y - mtn_top_y) as f32;
        let fill = mix(MTN_TOP, MTN_BOTTOM, ty);
        for x in 0..w {
            let fx = (x as f32 / w as f32 + ridge_shift).rem_euclid(1.0);
            if y as f32 >= ridge_at(fx) * h as f32 {
                img.put_pixel(
                    x as u32,
                    y as u32,
                    image::Rgba([fill[0], fill[1], fill[2], 255]),
                );
            }
        }
    }

    // Field gradient.
    for y in horizon_y..h {
        let t = (y - horizon_y) as f32 / (h - horizon_y) as f32;
        let c = mix(FIELD_TOP, FIELD_BOTTOM, t);
        for x in 0..w {
            img.put_pixel(x as u32, y as u32, image::Rgba([c[0], c[1], c[2], 255]));
        }
    }

    // Trees: narrow triangles rooted on the field line.
    for (fx, top, half_w) in TREES {
        let base_y = horizon_y as f32 + 0.012 * h as f32;
        let top_y = top * h as f32;
        let cx = fx * w as f32;
        let hw = half_w * w as f32;
        for y in top_y as i32..=base_y as i32 {
            let t = (y as f32 - top_y) / (base_y - top_y);
            let spread = (hw * t).ceil() as i32;
            let center = cx as i32;
            for x in (center - spread)..=(center + spread) {
                if x < 0 || x >= w || y < 0 || y >= h {
                    continue;
                }
                img.put_pixel(
                    x as u32,
                    y as u32,
                    image::Rgba([TREE[0], TREE[1], TREE[2], 255]),
                );
            }
        }
    }
}

/// The viewer's 1280×720 frame.
pub fn coast_frame_1280x720() -> Arc<RenderImage> {
    static IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let mut img = image::RgbaImage::new(1280, 720);
            paint_coast(&mut img);
            to_render_image(img)
        })
        .clone()
}

/// Library thumbnail (72×41 pt → 144×82 px).
pub fn ridge_thumb() -> Arc<RenderImage> {
    static IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let mut img = image::RgbaImage::new(144, 82);
            paint_coast(&mut img);
            to_render_image(img)
        })
        .clone()
}

/// "Golden hour": warm banded sunset (mock `.ph2`).
pub fn golden_thumb() -> Arc<RenderImage> {
    static IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let mut img = image::RgbaImage::new(144, 82);
            let bands: [(f32, Rgb); 4] = [
                (0.0, [233, 215, 194]),
                (0.45, [215, 167, 126]),
                (0.46, [138, 90, 60]),
                (1.0, [42, 29, 22]),
            ];
            for y in 0..82 {
                let t = y as f32 / 82.0;
                let c = if t <= bands[1].0 {
                    mix(bands[0].1, bands[1].1, t / bands[1].0)
                } else {
                    mix(
                        bands[2].1,
                        bands[3].1,
                        (t - bands[2].0) / (bands[3].0 - bands[2].0),
                    )
                };
                for x in 0..144 {
                    img.put_pixel(x, y, image::Rgba([c[0], c[1], c[2], 255]));
                }
            }
            to_render_image(img)
        })
        .clone()
}

/// "Interview A": a dark portrait silhouette (mock `.ph3`).
pub fn interview_thumb() -> Arc<RenderImage> {
    static IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let mut img = image::RgbaImage::new(144, 82);
            for y in 0..82 {
                for x in 0..144 {
                    img.put_pixel(x, y, image::Rgba([20, 21, 24, 255]));
                }
            }
            // Head: warm radial at 49%, 40%.
            let (cx, cy) = (0.49 * 144.0, 0.40 * 82.0);
            let (rx, ry) = (0.10 * 144.0, 0.17 * 82.0);
            for y in 0..82 {
                for x in 0..144 {
                    let d =
                        (((x as f32 - cx) / rx).powi(2) + ((y as f32 - cy) / ry).powi(2)).sqrt();
                    if d <= 1.0 {
                        let t = d;
                        let c = mix([140, 116, 104], [58, 48, 44], t);
                        img.put_pixel(x, y, image::Rgba([c[0], c[1], c[2], 255]));
                    }
                }
            }
            // Shoulders.
            let (scx, scy) = (0.49 * 144.0, 1.16 * 82.0);
            for y in (0.56 * 82.0) as i32..82 {
                for x in 0..144 {
                    let d = (((x as f32 - scx) / (0.25 * 144.0)).powi(2)
                        + ((y as f32 - scy) / (0.30 * 82.0)).powi(2))
                    .sqrt();
                    if d <= 1.0 {
                        img.put_pixel(x as u32, y as u32, image::Rgba([36, 38, 43, 255]));
                    }
                }
            }
            to_render_image(img)
        })
        .clone()
}

/// "Score v2": the audio tile — a waveform glyph on dark (mock `.ph4`).
pub fn score_thumb() -> Arc<RenderImage> {
    static IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let mut img = image::RgbaImage::new(144, 82);
            for y in 0..82 {
                for x in 0..144 {
                    img.put_pixel(x, y, image::Rgba([18, 18, 18, 255]));
                }
            }
            let mut state = 7u32;
            let bars = 23;
            let step = 144 / bars;
            for i in 0..bars {
                let r = next_rand(&mut state);
                let h = (14.0 + r * 54.0) as i32;
                let x = (i * step + step / 2).min(143);
                for y in (82 / 2 - h / 2)..(82 / 2 + h / 2) {
                    img.put_pixel(x, y as u32, image::Rgba([186, 186, 182, 255]));
                }
            }
            to_render_image(img)
        })
        .clone()
}

/// How many distinct frames a filmstrip cycles through.
pub const TILE_VARIANTS: usize = 4;

/// The clip's filmstrip: TILE_VARIANTS frames of its source at the source's
/// true shape (16:9), cycled so a strip reads as footage. 199×112 px each.
pub fn film_tiles(source: crate::view_model::LibraryItemId) -> Option<Vec<Arc<RenderImage>>> {
    let tiles = match source {
        1 => (0..TILE_VARIANTS).map(ridge_tile).collect::<Vec<_>>(),
        2 => (0..TILE_VARIANTS).map(golden_tile).collect::<Vec<_>>(),
        3 => (0..TILE_VARIANTS).map(interview_tile).collect::<Vec<_>>(),
        _ => return None,
    };
    Some(tiles)
}

fn tile_from(paint: impl FnOnce(&mut image::RgbaImage)) -> Arc<RenderImage> {
    let mut img = image::RgbaImage::new(199, 112);
    paint(&mut img);
    to_render_image(img)
}

fn ridge_tile(variant: usize) -> Arc<RenderImage> {
    static TILES: [OnceLock<Arc<RenderImage>>; TILE_VARIANTS] =
        [const { OnceLock::new() }; TILE_VARIANTS];
    TILES[variant % TILE_VARIANTS]
        .get_or_init(|| {
            let sun = 0.62 + 0.12 * variant as f32;
            let shift = variant as f32 * 0.035;
            tile_from(|img| paint_coast_frame(img, sun, shift))
        })
        .clone()
}

fn golden_tile(variant: usize) -> Arc<RenderImage> {
    static TILES: [OnceLock<Arc<RenderImage>>; TILE_VARIANTS] =
        [const { OnceLock::new() }; TILE_VARIANTS];
    TILES[variant % TILE_VARIANTS]
        .get_or_init(|| {
            tile_from(|img| {
                // The same warm bands; the horizon line drifts a pixel or two
                // per frame, the way a handheld shot breathes.
                let horizon = 45 + (variant % 2) * 2;
                for y in 0..112 {
                    let t = y as f32 / 112.0;
                    let c = if t <= 0.45 {
                        mix([233, 215, 194], [215, 167, 126], t / 0.45)
                    } else {
                        mix(
                            [138, 90, 60],
                            [42, 29, 22],
                            (y as f32 - horizon as f32).max(0.0) / (112.0 - horizon as f32),
                        )
                    };
                    for x in 0..199 {
                        img.put_pixel(x, y, image::Rgba([c[0], c[1], c[2], 255]));
                    }
                }
            })
        })
        .clone()
}

fn interview_tile(variant: usize) -> Arc<RenderImage> {
    static TILES: [OnceLock<Arc<RenderImage>>; TILE_VARIANTS] =
        [const { OnceLock::new() }; TILE_VARIANTS];
    TILES[variant % TILE_VARIANTS]
        .get_or_init(|| {
            tile_from(|img| {
                for y in 0..112 {
                    for x in 0..199 {
                        img.put_pixel(x, y, image::Rgba([20, 21, 24, 255]));
                    }
                }
                // The head sways a few pixels across the frames.
                let sway = (variant as f32 - 1.5) * 6.0;
                let (cx, cy) = (0.49 * 199.0 + sway, 0.42 * 112.0);
                let (rx, ry) = (0.13 * 199.0, 0.24 * 112.0);
                for y in 0..112 {
                    for x in 0..199 {
                        let d = (((x as f32 - cx) / rx).powi(2) + ((y as f32 - cy) / ry).powi(2))
                            .sqrt();
                        if d <= 1.0 {
                            let c = mix([140, 116, 104], [58, 48, 44], d);
                            img.put_pixel(x, y, image::Rgba([c[0], c[1], c[2], 255]));
                        }
                    }
                }
                let (scx, scy) = (0.49 * 199.0 + sway * 0.5, 1.16 * 112.0);
                for y in (0.56 * 112.0) as i32..112 {
                    for x in 0..199 {
                        let d = (((x as f32 - scx) / (0.25 * 199.0)).powi(2)
                            + ((y as f32 - scy) / (0.30 * 112.0)).powi(2))
                        .sqrt();
                        if d <= 1.0 {
                            img.put_pixel(x as u32, y as u32, image::Rgba([36, 38, 43, 255]));
                        }
                    }
                }
            })
        })
        .clone()
}

/// Synthesised loudness peaks: the mock's `wave()` envelope, optionally with a
/// quiet stretch (Score v2 ducking under A1). `values_per_second` ≈ 100.
pub fn synth_waveform(duration: f64, seed: u32, quiet: Option<(f64, f64)>) -> Vec<f32> {
    let count = (duration * 100.0).ceil() as usize;
    let mut peaks = Vec::with_capacity(count);
    let mut state = seed;
    for i in 0..count {
        let r = next_rand(&mut state) as f64;
        let t = i as f64 / 100.0;
        let mut env = 0.35 + 0.65 * (t / 9.0 + seed as f64 * 0.1).sin().abs();
        if quiet.is_some_and(|(q0, q1)| t > q0 && t < q1) {
            env *= 0.28;
        }
        peaks.push((((r * 0.7 + 0.3) * env).clamp(0.06, 1.0)) as f32);
    }
    peaks
}

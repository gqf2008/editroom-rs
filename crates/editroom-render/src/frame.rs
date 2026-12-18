//! The image type that flows through the compositor: BGRA8, straight alpha,
//! rows tightly packed. Memory order is B, G, R, A — the same layout
//! `editroom-media::BgraFrame` hands out and FFmpeg's `rawvideo bgra` pipe
//! expects, so no conversion is needed at either end.

use crate::blend::BlendMode;
use crate::error::RenderError;

/// Maximum pixels in any frame (64 MP, the same bound text rasterisation uses).
pub const MAX_PIXELS: usize = 64_000_000;
/// Maximum width or height of a frame in pixels.
pub const MAX_DIMENSION: u32 = 16_384;

/// Checked BGRA8 byte length for a `width × height` frame. `None` when the
/// dimensions are zero, exceed [`MAX_DIMENSION`] or [`MAX_PIXELS`], or would
/// overflow `usize`.
pub fn checked_bgra_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return None;
    }
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels > MAX_PIXELS {
        return None;
    }
    pixels.checked_mul(4)
}

/// One colour, channels 0...1 (gamma-encoded, as the original's `RGBA`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba::new(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
    pub const TRANSPARENT: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.0);

    /// A colour from 0...1 channels (clamped only when written to pixels).
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Rgba {
        Rgba { r, g, b, a }
    }

    /// From 0...255 channels (the original project JSON stores 0...1, but
    /// solids parsed from older documents may be 0...1; this is for tests and
    /// palette code).
    pub fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Rgba {
        Rgba {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: f32::from(a) / 255.0,
        }
    }

    /// Clamped to bytes in BGRA order.
    pub fn to_bgra_u8(self) -> [u8; 4] {
        [to_u8(self.b), to_u8(self.g), to_u8(self.r), to_u8(self.a)]
    }

    /// Same pixel with every channel multiplied by `k` (clamped 0...1).
    pub fn scaled(self, k: f32) -> Rgba {
        let k = k.clamp(0.0, 1.0);
        Rgba {
            r: self.r * k,
            g: self.g * k,
            b: self.b * k,
            a: self.a * k,
        }
    }
}

fn to_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// A BGRA8 frame with straight (non-premultiplied) alpha, rows tightly packed.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes in B, G, R, A order.
    pub data: Vec<u8>,
}

impl Frame {
    /// A frame of one colour everywhere. Panics if the dimensions exceed the
    /// frame limits — callers taking untrusted sizes use [`Frame::try_filled`]
    /// or validate first.
    pub fn filled(width: u32, height: u32, color: Rgba) -> Frame {
        Frame::try_filled(width, height, color)
            .unwrap_or_else(|error| panic!("Frame::filled: {error}"))
    }

    /// Checked constructor: rejects zero, oversized or overflowing dimensions
    /// with [`RenderError::InvalidSpec`].
    pub fn try_filled(width: u32, height: u32, color: Rgba) -> Result<Frame, RenderError> {
        let len = checked_bgra_len(width, height).ok_or_else(|| {
            RenderError::InvalidSpec(format!(
                "frame size {width}x{height} exceeds the {} px / {} MP limit",
                MAX_DIMENSION,
                MAX_PIXELS / 1_000_000
            ))
        })?;
        let mut frame = Frame {
            width,
            height,
            data: vec![0; len],
        };
        frame.fill(color);
        Ok(frame)
    }

    /// A transparent frame (see [`Frame::filled`] for the size limit).
    pub fn transparent(width: u32, height: u32) -> Frame {
        Frame::filled(width, height, Rgba::TRANSPARENT)
    }

    /// Wraps an existing tightly-packed BGRA8 buffer. Returns `None` when the
    /// dimensions exceed the frame limits, overflow, or do not match `data`.
    pub fn from_bgra(width: u32, height: u32, data: Vec<u8>) -> Option<Frame> {
        let expected = checked_bgra_len(width, height)?;
        (data.len() == expected).then_some(Frame {
            width,
            height,
            data,
        })
    }

    /// Number of pixels (validated at construction, so cannot overflow).
    pub fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// The pixel at `(x, y)`; transparent outside the frame.
    pub fn get(&self, x: u32, y: u32) -> Rgba {
        if x >= self.width || y >= self.height {
            return Rgba::TRANSPARENT;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let d = &self.data;
        Rgba {
            b: f32::from(d[i]) / 255.0,
            g: f32::from(d[i + 1]) / 255.0,
            r: f32::from(d[i + 2]) / 255.0,
            a: f32::from(d[i + 3]) / 255.0,
        }
    }

    /// Writes one pixel; out-of-bounds writes are ignored.
    pub fn set(&mut self, x: u32, y: u32, color: Rgba) {
        if x >= self.width || y >= self.height {
            return;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let [b, g, r, a] = color.to_bgra_u8();
        self.data[i] = b;
        self.data[i + 1] = g;
        self.data[i + 2] = r;
        self.data[i + 3] = a;
    }

    /// Sets every pixel to `color`.
    pub fn fill(&mut self, color: Rgba) {
        let [b, g, r, a] = color.to_bgra_u8();
        if b == g && g == r && r == a {
            self.data.fill(b);
            return;
        }
        for chunk in self.data.as_chunks_mut::<4>().0 {
            chunk[0] = b;
            chunk[1] = g;
            chunk[2] = r;
            chunk[3] = a;
        }
    }

    /// Composites another same-sized frame over this one with `opacity`
    /// (0...1) and `mode`, in place. Different sizes are ignored.
    pub fn composite_over(&mut self, src: &Frame, opacity: f32, mode: BlendMode) {
        if self.width != src.width || self.height != src.height {
            return;
        }
        for y in 0..self.height {
            for x in 0..self.width {
                let base = self.get(x, y);
                let top = src.get(x, y);
                self.set(
                    x,
                    y,
                    crate::blend::composite_pixel(base, top, opacity, mode),
                );
            }
        }
    }

    /// An integer window of this frame: `(x, y)` is the top-left corner and
    /// `width × height` the output size. Pixels outside the frame read as
    /// transparent. Returns an empty `0×0` frame for invalid dimensions
    /// (zero, above the frame limits, or overflowing).
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Frame {
        let Some(len) = checked_bgra_len(width, height) else {
            return Frame {
                width: 0,
                height: 0,
                data: Vec::new(),
            };
        };
        let mut out = Frame {
            width,
            height,
            data: vec![0; len],
        };
        if self.width == 0 || self.height == 0 || width == 0 || height == 0 {
            return out;
        }
        // Copy row by row the part of the window that lies inside the frame.
        let src_stride = self.width as usize * 4;
        let dst_stride = width as usize * 4;
        let copy_w = width.min(self.width.saturating_sub(x));
        if copy_w == 0 || y >= self.height || x >= self.width {
            return out;
        }
        let copy_h = height.min(self.height - y);
        for row in 0..copy_h {
            let src_start = (y + row) as usize * src_stride + x as usize * 4;
            let dst_start = row as usize * dst_stride;
            let bytes = copy_w as usize * 4;
            out.data[dst_start..dst_start + bytes]
                .copy_from_slice(&self.data[src_start..src_start + bytes]);
        }
        out
    }

    /// The smallest `(x0, y0, x1, y1)` rectangle (end exclusive) holding
    /// every pixel with non-zero alpha, or `None` when the frame is fully
    /// transparent.
    pub fn alpha_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0;
        let mut max_y = 0;
        let mut any = false;
        for y in 0..self.height {
            let row = &self.data[y as usize * self.width as usize * 4..];
            for x in 0..self.width {
                if row[x as usize * 4 + 3] != 0 {
                    any = true;
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        any.then_some((min_x, min_y, max_x + 1, max_y + 1))
    }

    /// Bilinear sample at continuous pixel coordinates (pixel `(i, j)` covers
    /// `[i, i+1) x [j, j+1)` and has its centre at `(i+0.5, j+0.5)`).
    /// Returns transparent outside the frame. Straight alpha is premultiplied
    /// for the interpolation so transparent neighbours do not bleed dark fringes.
    pub fn sample_bilinear(&self, x: f32, y: f32) -> Rgba {
        if !(x >= 0.0 && y >= 0.0 && x < self.width as f32 && y < self.height as f32) {
            return Rgba::TRANSPARENT;
        }
        let u = x - 0.5;
        let v = y - 0.5;
        let x0 = u.floor() as i32;
        let y0 = v.floor() as i32;
        let fx = u - x0 as f32;
        let fy = v - y0 as f32;
        let w = self.width as i32;
        let h = self.height as i32;
        // Edge pixels repeat outward so scaling up never fades the frame's
        // own border to transparent (swscale's edge extension).
        let xa = x0.clamp(0, w - 1) as usize;
        let xb = (x0 + 1).clamp(0, w - 1) as usize;
        let ya = y0.clamp(0, h - 1) as usize;
        let yb = (y0 + 1).clamp(0, h - 1) as usize;
        let stride = w as usize * 4;
        let ia = ya * stride;
        let ib = yb * stride;
        let i00 = ia + xa * 4;
        let i10 = ia + xb * 4;
        let i01 = ib + xa * 4;
        let i11 = ib + xb * 4;
        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;
        let d = &self.data;
        const INV: f32 = 1.0 / 255.0;
        let mut acc = [0.0f32; 4];
        for (i, weight) in [(i00, w00), (i10, w10), (i01, w01), (i11, w11)] {
            let pa = f32::from(d[i + 3]) * INV;
            let wa = weight * pa;
            acc[0] += f32::from(d[i + 2]) * INV * wa;
            acc[1] += f32::from(d[i + 1]) * INV * wa;
            acc[2] += f32::from(d[i]) * INV * wa;
            acc[3] += wa;
        }
        if acc[3] <= 1e-6 {
            Rgba::TRANSPARENT
        } else {
            Rgba {
                r: acc[0] / acc[3],
                g: acc[1] / acc[3],
                b: acc[2] / acc[3],
                a: acc[3],
            }
        }
    }
}

/// Averages the absolute per-channel difference between two same-sized
/// frames (0...255 scale), skipping alpha. Used by the export evidence check.
pub fn mean_abs_diff(a: &Frame, b: &Frame) -> f64 {
    if a.width != b.width || a.height != b.height {
        return f64::NAN;
    }
    let mut sum = 0u64;
    let mut count = 0u64;
    for (pa, pb) in a
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.data.as_chunks::<4>().0.iter())
    {
        for c in 0..3 {
            sum += u64::from(pa[c].abs_diff(pb[c]));
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        sum as f64 / count as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_memory_order_round_trips() {
        let mut frame = Frame::transparent(2, 1);
        frame.set(0, 0, Rgba::new(1.0, 0.5, 0.25, 1.0));
        assert_eq!(frame.data[0..4], [64, 128, 255, 255]);
        let p = frame.get(0, 0);
        assert!((p.r - 1.0).abs() < 1e-2 && (p.g - 0.5).abs() < 1e-2 && (p.b - 0.25).abs() < 1e-2);
        assert_eq!(frame.get(5, 0), Rgba::TRANSPARENT);
    }

    #[test]
    fn bilinear_interpolates_between_pixel_centres() {
        let mut frame = Frame::filled(2, 1, Rgba::new(0.0, 0.0, 0.0, 1.0));
        frame.set(1, 0, Rgba::new(1.0, 1.0, 1.0, 1.0));
        let mid = frame.sample_bilinear(1.0, 0.5);
        assert!(
            (mid.r - 0.5).abs() < 1e-3,
            "midpoint between two pixels is half: {mid:?}"
        );
        assert_eq!(frame.sample_bilinear(-0.1, 0.5), Rgba::TRANSPARENT);
        let at_center = frame.sample_bilinear(0.5, 0.5);
        assert!(at_center.r.abs() < 1e-3);
    }

    #[test]
    fn bilinear_does_not_bleed_transparent_neighbours() {
        let mut frame = Frame::transparent(2, 1);
        frame.set(0, 0, Rgba::new(1.0, 0.0, 0.0, 1.0));
        // Right neighbour is transparent; the interpolated colour stays red, alpha halves.
        let mid = frame.sample_bilinear(1.0, 0.5);
        assert!((mid.r - 1.0).abs() < 1e-3);
        assert!((mid.a - 0.5).abs() < 1e-3);
    }

    #[test]
    fn frame_size_limits_reject_overflow_and_oversize() {
        assert!(checked_bgra_len(0, 4).is_none());
        assert!(checked_bgra_len(4, 4).is_some());
        assert!(checked_bgra_len(u32::MAX, u32::MAX).is_none());
        assert!(checked_bgra_len(MAX_DIMENSION + 1, 1).is_none());
        assert!(checked_bgra_len(10_000, 10_000).is_none(), "100 MP > 64 MP");
        assert!(Frame::from_bgra(u32::MAX, 2, vec![0; 8]).is_none());
        assert!(Frame::try_filled(u32::MAX, u32::MAX, Rgba::WHITE).is_err());
        assert!(Frame::try_filled(10_000, 10_000, Rgba::WHITE).is_err());
        let ok = Frame::try_filled(4, 2, Rgba::WHITE).expect("small frame");
        assert_eq!(ok.pixels(), 8);
    }

    #[test]
    fn crop_takes_an_integer_window_and_handles_edges() {
        let mut src = Frame::filled(4, 3, Rgba::new(1.0, 0.0, 0.0, 1.0));
        src.set(2, 1, Rgba::new(0.0, 1.0, 0.0, 1.0));
        let out = src.crop(1, 1, 2, 2);
        assert_eq!((out.width, out.height), (2, 2));
        assert!(
            out.get(1, 0).g > 0.9,
            "green pixel lands at the window's (1,0)"
        );
        assert!(out.get(0, 0).r > 0.9);
        // A window crossing the frame edge is transparent outside.
        let edge = src.crop(3, 2, 2, 2);
        assert!(edge.get(0, 0).r > 0.9, "inside corner copied");
        assert_eq!(edge.get(1, 0), Rgba::TRANSPARENT);
        assert_eq!(edge.get(0, 1), Rgba::TRANSPARENT);
        // Invalid sizes yield an empty frame.
        assert_eq!(
            (src.crop(0, 0, 0, 2).width, src.crop(0, 0, 0, 2).height),
            (0, 0)
        );
        assert_eq!(src.crop(0, 0, 20_000, 2).width, 0);
    }

    #[test]
    fn mean_abs_diff_is_zero_for_equal_frames() {
        let a = Frame::filled(4, 4, Rgba::WHITE);
        assert_eq!(mean_abs_diff(&a, &a), 0.0);
        let b = Frame::filled(4, 4, Rgba::BLACK);
        assert!((mean_abs_diff(&a, &b) - 255.0).abs() < 1e-9);
    }
}

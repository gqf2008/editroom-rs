//! `BgraFrame`: the display-ready image type that crosses the crate
//! boundary. Everything the UI ever sees is one of these: already rotated
//! into display orientation and tightly packed (no sws stride padding).

use std::time::Duration;

/// One decoded, converted, display-oriented frame: BGRA8, rows tightly
/// packed (`width * 4` bytes per row, no padding), ready for GPUI's
/// `RenderImage`/`RgbaImage`.
///
/// Note on channels: GPUI reads BGRA buffers as RGBA (`RgbaImage`), i.e. it
/// treats the bytes as R,G,B,A in memory order. We therefore scale *to*
/// BGRA with sws and hand the same buffer over untouched — the byte order
/// convention that Spike A validated end-to-end on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct BgraFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    /// Presentation timestamp of the frame shown at this time.
    pub pts: Duration,
}

impl BgraFrame {
    /// Bytes per pixel of the BGRA8 layout.
    const BPP: usize = 4;

    /// Builds a tight, display-oriented frame from a sws output whose rows
    /// may be padded to an alignment stride (aerodesk #487: width 1470
    /// → stride 5888 for a 5880-byte row; a flat copy skews the image
    /// diagonally). `rotation` is the clockwise angle (0/90/180/270) that
    /// turns raw decoded pixels into display orientation.
    pub(crate) fn from_strided_bgra(
        src: &[u8],
        stride: usize,
        width: u32,
        height: u32,
        pts: Duration,
        rotation: u16,
    ) -> BgraFrame {
        Self::from_strided_bgra_into(Vec::new(), src, stride, width, height, pts, rotation)
    }

    /// Same, reusing `buffer` when its capacity fits the target size (the
    /// frame pool's recycle path).
    pub(crate) fn from_strided_bgra_into(
        mut buffer: Vec<u8>,
        src: &[u8],
        stride: usize,
        width: u32,
        height: u32,
        pts: Duration,
        rotation: u16,
    ) -> BgraFrame {
        let (w, h) = (width as usize, height as usize);
        let row = w * BgraFrame::BPP;
        match rotation {
            0 => {
                let needed = row * h;
                if buffer.len() < needed {
                    buffer.resize(needed, 0);
                }
                // Every byte of [0, needed) is overwritten by the row copies
                // below — no need to zero 33 MB of 4K buffer per frame.
                if stride == row {
                    buffer[..needed].copy_from_slice(&src[..needed]);
                } else {
                    for y in 0..h {
                        buffer[y * row..(y + 1) * row]
                            .copy_from_slice(&src[y * stride..y * stride + row]);
                    }
                }
                buffer.truncate(needed);
                BgraFrame {
                    width: w as u32,
                    height: h as u32,
                    data: buffer,
                    pts,
                }
            }
            _ => rotate_and_pack(src, stride, width, height, pts, rotation),
        }
    }

    /// Scales the frame down (never up) so `width <= max_width`, keeping the
    /// aspect ratio. Box (area-average) filter: cheap and clean enough for
    /// thumbnails and filmstrips.
    pub fn scaled(&self, max_width: u32) -> BgraFrame {
        if max_width == 0 || self.width <= max_width {
            return self.clone();
        }
        let new_w = max_width;
        let new_h =
            ((u64::from(self.height) * u64::from(max_width)) / u64::from(self.width)).max(1) as u32;
        let mut data = vec![0u8; buffer_size(new_w, new_h)];
        let sx = f64::from(self.width) / f64::from(new_w);
        let sy = f64::from(self.height) / f64::from(new_h);
        for dy in 0..new_h as usize {
            let y0 = (dy as f64 * sy) as usize;
            let y1 = (((dy + 1) as f64 * sy) as usize).clamp(y0 + 1, self.height as usize);
            for dx in 0..new_w as usize {
                let x0 = (dx as f64 * sx) as usize;
                let x1 = (((dx + 1) as f64 * sx) as usize).clamp(x0 + 1, self.width as usize);
                let (mut b, mut g, mut r, mut a) = (0u32, 0u32, 0u32, 0u32);
                for y in y0..y1 {
                    let row = y * self.width as usize * BgraFrame::BPP;
                    for x in x0..x1 {
                        let px = row + x * BgraFrame::BPP;
                        b += u32::from(self.data[px]);
                        g += u32::from(self.data[px + 1]);
                        r += u32::from(self.data[px + 2]);
                        a += u32::from(self.data[px + 3]);
                    }
                }
                let n = ((x1 - x0) * (y1 - y0)) as u32;
                let out = (dy * new_w as usize + dx) * BgraFrame::BPP;
                data[out] = (b / n) as u8;
                data[out + 1] = (g / n) as u8;
                data[out + 2] = (r / n) as u8;
                data[out + 3] = (a / n) as u8;
            }
        }
        BgraFrame {
            width: new_w,
            height: new_h,
            data,
            pts: self.pts,
        }
    }
}

/// Total buffer size of a tight BGRA8 buffer.
fn buffer_size(width: u32, height: u32) -> usize {
    width as usize * BgraFrame::BPP * height as usize
}

/// Rotates a strided BGRA buffer by `rotation` clockwise degrees into a
/// tight buffer. 90/270 swap the dimensions; 180 keeps them.
fn rotate_and_pack(
    src: &[u8],
    stride: usize,
    width: u32,
    height: u32,
    pts: Duration,
    rotation: u16,
) -> BgraFrame {
    let (w, h) = (width as usize, height as usize);
    let (dw, dh) = match rotation {
        90 | 270 => (h, w),
        _ => (w, h),
    };
    let mut data = vec![0u8; buffer_size(dw as u32, dh as u32)];
    for y in 0..h {
        let src_row = y * stride;
        for x in 0..w {
            let s = src_row + x * BgraFrame::BPP;
            let (dx, dy) = match rotation {
                // 90° clockwise: dest row is a source column, bottom-up.
                90 => (h - 1 - y, x),
                // 180°: mirror both axes.
                180 => (w - 1 - x, h - 1 - y),
                // 270° clockwise (= 90° counter-clockwise): source column,
                // top-down, into dest rows in reverse order.
                _ => (y, w - 1 - x),
            };
            let d = (dy * dw + dx) * BgraFrame::BPP;
            data[d..d + BgraFrame::BPP].copy_from_slice(&src[s..s + BgraFrame::BPP]);
        }
    }
    BgraFrame {
        width: dw as u32,
        height: dh as u32,
        data,
        pts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(frame: &BgraFrame, x: usize, y: usize) -> [u8; 4] {
        let at = (y * frame.width as usize + x) * BgraFrame::BPP;
        [
            frame.data[at],
            frame.data[at + 1],
            frame.data[at + 2],
            frame.data[at + 3],
        ]
    }

    /// A tight buffer passes through untouched (the fast path).
    #[test]
    fn zero_rotation_of_a_tight_buffer_is_a_copy() {
        let src: Vec<u8> = (0..2 * 2 * 4).map(|i| i as u8).collect();
        let frame = BgraFrame::from_strided_bgra(&src, 2 * 4, 2, 2, Duration::ZERO, 0);
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(frame.data, src);
    }

    /// Regression (aerodesk #487): a padded stride must not skew the image.
    #[test]
    fn padded_stride_is_packed_row_by_row() {
        // 2x2 image, stride 12 (one pixel of padding per row).
        let src = [
            10, 11, 12, 99, 20, 21, 22, 99, 30, 31, 32, 99, // row 0 + pad
            40, 41, 42, 99, 50, 51, 52, 99, 60, 61, 62, 99, // row 1 + pad
        ];
        let frame = BgraFrame::from_strided_bgra(&src, 12, 2, 2, Duration::ZERO, 0);
        assert_eq!(pixel(&frame, 0, 0), [10, 11, 12, 99]);
        assert_eq!(pixel(&frame, 1, 0), [20, 21, 22, 99]);
        assert_eq!(pixel(&frame, 0, 1), [40, 41, 42, 99]);
        assert_eq!(pixel(&frame, 1, 1), [50, 51, 52, 99]);
        assert_eq!(frame.data.len(), 16);
    }

    /// 90° clockwise swaps dimensions: dest row 0 is the source's last
    /// column read top-to-bottom? No: its first row is the source's left
    /// column read bottom-up.
    #[test]
    fn rotation_90_swaps_dimensions_and_maps_pixels() {
        // 3x2 source, distinctive per-pixel colors: value = 10*x + y.
        let src: Vec<u8> = (0..3 * 2)
            .map(|i| (10 * (i % 3) + (i / 3)) as u8)
            .flat_map(|v| [v, v, v, 255])
            .collect();
        let frame = BgraFrame::from_strided_bgra(&src, 3 * 4, 3, 2, Duration::ZERO, 90);
        assert_eq!((frame.width, frame.height), (2, 3));
        // 90° CW: dest(x' = H-1-y, y' = x). Source (0,0)=0 lands at
        // dest (x'=1, y'=0); source (2,1)=21 lands at dest (x'=0, y'=2).
        assert_eq!(pixel(&frame, 1, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&frame, 0, 2), [21, 21, 21, 255]);
        // Full check via round trip: rotating the 90° result by 270 CW is
        // the identity (same pixels, original orientation).
        let back = rotate_and_pack(
            &frame.data,
            frame.width as usize * 4,
            frame.width,
            frame.height,
            Duration::ZERO,
            270,
        );
        assert_eq!((back.width, back.height), (3, 2));
        for y in 0..2usize {
            for x in 0..3usize {
                let expect = (10 * x + y) as u8;
                assert_eq!(pixel(&back, x, y), [expect, expect, expect, 255]);
            }
        }
    }

    /// 180° mirrors both axes.
    #[test]
    fn rotation_180_mirrors() {
        let src: Vec<u8> = (0..3 * 2)
            .map(|i| (10 * (i % 3) + (i / 3)) as u8)
            .flat_map(|v| [v, v, v, 255])
            .collect();
        let frame = BgraFrame::from_strided_bgra(&src, 3 * 4, 3, 2, Duration::ZERO, 180);
        assert_eq!((frame.width, frame.height), (3, 2));
        assert_eq!(pixel(&frame, 2, 1), [0, 0, 0, 255]);
        assert_eq!(pixel(&frame, 0, 0), [21, 21, 21, 255]);
    }

    /// `scaled` shrinks, keeps the aspect ratio and never upscales.
    #[test]
    fn scaled_keeps_ratio_and_never_upscales() {
        let frame = BgraFrame {
            width: 320,
            height: 180,
            data: vec![128; buffer_size(320, 180)],
            pts: Duration::ZERO,
        };
        let small = frame.scaled(160);
        assert_eq!((small.width, small.height), (160, 90));
        // Already narrow: unchanged.
        let same = small.scaled(320);
        assert_eq!((same.width, same.height), (160, 90));
        // Round down to at least one pixel of height.
        let thin = BgraFrame {
            width: 100,
            height: 3,
            data: vec![7; buffer_size(100, 3)],
            pts: Duration::ZERO,
        };
        let squashed = thin.scaled(1000);
        assert_eq!((squashed.width, squashed.height), (100, 3));
    }

    /// A uniform image stays uniform through the box filter.
    #[test]
    fn scaled_of_uniform_is_uniform() {
        let frame = BgraFrame {
            width: 40,
            height: 20,
            data: {
                let mut v = Vec::new();
                for _ in 0..40 * 20 {
                    v.extend_from_slice(&[10, 20, 30, 255]);
                }
                v
            },
            pts: Duration::ZERO,
        };
        let small = frame.scaled(10);
        let expected: Vec<u8> = [10u8, 20, 30, 255]
            .into_iter()
            .cycle()
            .take(10 * 5 * 4)
            .collect();
        assert_eq!(small.data, expected);
    }
}

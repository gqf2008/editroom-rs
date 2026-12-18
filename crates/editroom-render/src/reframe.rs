//! Output shape and framing: fitting a picture into a canvas (`fit` /
//! letterbox) or filling and centre-cropping (`fill`), aspect presets
//! (9:16, 1:1, 16:9, arbitrary `w:h`) and whole-frame reframing.

use crate::frame::{Frame, MAX_DIMENSION, Rgba, checked_bgra_len};

/// How a source frame is placed in an output frame of a different shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FitMode {
    /// Fit the whole source inside the output, letterboxing/pillarboxing
    /// with the background colour (the original compositor's default fit:
    /// `min(w/e.w, h/e.h)`).
    #[default]
    Letterbox,
    /// Cover the output with the source and crop the overflow, centred.
    Fill,
}

impl FitMode {
    pub fn from_key(key: &str) -> Option<FitMode> {
        match key.trim().to_ascii_lowercase().as_str() {
            "letterbox" | "fit" | "contain" => Some(FitMode::Letterbox),
            "fill" | "crop" | "cover" => Some(FitMode::Fill),
            _ => None,
        }
    }
}

/// Where a fitted source lands in the canvas: scale (source pixels →
/// canvas pixels) and the fitted image's top-left corner in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub scale: f32,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// Computes how a `src_w × src_h` picture is placed in a `dst_w × dst_h`
/// canvas under `fit`.
pub fn fit_placement(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32, fit: FitMode) -> Placement {
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let dw = dst_w.max(1) as f32;
    let dh = dst_h.max(1) as f32;
    let s = match fit {
        FitMode::Letterbox => (dw / sw).min(dh / sh),
        FitMode::Fill => (dw / sw).max(dh / sh),
    };
    let width = sw * s;
    let height = sh * s;
    Placement {
        scale: s,
        left: (dw - width) / 2.0,
        top: (dh - height) / 2.0,
        width,
        height,
    }
}

/// An output shape and how to frame the source in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReframeSpec {
    pub width: u32,
    pub height: u32,
    pub fit: FitMode,
    pub background: Rgba,
}

impl ReframeSpec {
    /// A spec with an opaque black background.
    pub fn new(width: u32, height: u32, fit: FitMode) -> ReframeSpec {
        ReframeSpec {
            width,
            height,
            fit,
            background: Rgba::BLACK,
        }
    }

    /// Output size for a frame of `src_w × src_h` at an aspect ratio like
    /// `"9:16"`, `"1:1"`, `"16:9"` or any `"w:h"`. The short side of the
    /// source is kept as the short side of the output (1080 for a 1080p
    /// project), so a 1920×1080 project becomes 1080×1920 vertical, 1080×1080
    /// square, 1080×1350 at 4:5 and 2520×1080 at 21:9; dimensions are rounded
    /// to even numbers (encoders prefer even sizes).
    pub fn size_for_aspect(src_w: u32, src_h: u32, aspect: &str) -> Option<(u32, u32)> {
        let (aw, ah) = parse_aspect(aspect)?;
        let base = src_w.min(src_h).clamp(2, MAX_DIMENSION) as f64;
        let (w, h) = if aw >= ah {
            (base * aw / ah, base)
        } else {
            (base, base * ah / aw)
        };
        if !w.is_finite() || !h.is_finite() {
            return None;
        }
        // Clamp to the frame bound before casting so huge ratios such as
        // "1e10:1" saturate at MAX_DIMENSION instead of overflowing.
        let clamp = |v: f64| -> u32 {
            if v <= 2.0 {
                2
            } else if v >= f64::from(MAX_DIMENSION) {
                MAX_DIMENSION
            } else {
                v.round() as u32
            }
        };
        Some((even(clamp(w)), even(clamp(h))))
    }
}

/// Parses `"9:16"`, `"1:1"`, `"21:9"`, `"4x5"` (w:h). Zero or negative parts
/// are rejected.
pub fn parse_aspect(aspect: &str) -> Option<(f64, f64)> {
    let sep = if aspect.contains(':') {
        ':'
    } else if aspect.contains('x') {
        'x'
    } else {
        return None;
    };
    let (a, b) = aspect.split_once(sep)?;
    let aw: f64 = a.trim().parse().ok()?;
    let ah: f64 = b.trim().parse().ok()?;
    (aw > 0.0 && ah > 0.0 && aw.is_finite() && ah.is_finite()).then_some((aw, ah))
}

fn even(n: u32) -> u32 {
    let n = n.clamp(2, MAX_DIMENSION);
    if n.is_multiple_of(2) {
        n
    } else {
        n.saturating_add(1).min(MAX_DIMENSION)
    }
}

/// Reframes `src` into an output frame of `spec.width × spec.height`: either
/// letterboxed on the background or filled and centre-cropped, with bilinear
/// sampling.
pub fn reframe(src: &Frame, spec: &ReframeSpec) -> Frame {
    let Some((width, height)) =
        checked_bgra_len(spec.width, spec.height).map(|_| (spec.width, spec.height))
    else {
        // Invalid output size: return an empty frame rather than allocating
        // an unbounded buffer or overflowing.
        return Frame {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
    };
    let mut out = Frame::filled(width, height, spec.background);
    if src.width == 0 || src.height == 0 {
        return out;
    }
    let placement = fit_placement(src.width, src.height, spec.width, spec.height, spec.fit);
    for y in 0..out.height {
        for x in 0..out.width {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let sx = (px - placement.left) / placement.scale;
            let sy = (py - placement.top) / placement.scale;
            if sx < 0.0 || sy < 0.0 || sx >= src.width as f32 || sy >= src.height as f32 {
                continue;
            }
            let sample = src.sample_bilinear(sx, sy);
            if sample.a <= 0.0 {
                continue;
            }
            let under = out.get(x, y);
            out.set(
                x,
                y,
                crate::blend::composite_pixel(under, sample, 1.0, crate::blend::BlendMode::Normal),
            );
        }
    }
    out
}

/// The cover canvas and crop window of the original `CompositionBuilder.build`
/// reframe branch: lay the sequence out on a canvas that keeps the source
/// aspect ratio and *covers* the output size, then take an output-sized
/// window around `(center_x, center_y)` (0...1 across/down, clamped). When the
/// aspects match (within 0.001) the canvas is the output size and the offset
/// is zero. Returns `(canvas_width, canvas_height, offset_x, offset_y)` in
/// top-down pixels; `center_*` and the canvas size are clamped to valid
/// ranges.
pub fn cover_canvas(
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    center_x: f64,
    center_y: f64,
) -> (u32, u32, u32, u32) {
    let sw = src_w.max(1) as f64;
    let sh = src_h.max(1) as f64;
    let ow = out_w.max(1) as f64;
    let oh = out_h.max(1) as f64;
    let pa = sw / sh;
    let oa = ow / oh;
    if (pa - oa).abs() <= 0.001 {
        return (out_w, out_h, 0, 0);
    }
    let (cw, ch) = if pa > oa {
        ((oh * pa).round(), oh)
    } else {
        (ow, (ow / pa).round())
    };
    let cx = if center_x.is_finite() {
        center_x.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let cy = if center_y.is_finite() {
        center_y.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let max_x = (cw - ow).max(0.0);
    let max_y = (ch - oh).max(0.0);
    let ox = (cx * cw - ow / 2.0).clamp(0.0, max_x);
    let oy = (cy * ch - oh / 2.0).clamp(0.0, max_y);
    (
        cw.max(ow).max(1.0) as u32,
        ch.max(oh).max(1.0) as u32,
        ox.round().clamp(0.0, max_x) as u32,
        oy.round().clamp(0.0, max_y) as u32,
    )
}

/// Reframes `src` to a `width × height` output with the cover-canvas crop
/// semantics of the original `CompositionBuilder.build` reframe branch (see
/// [`cover_canvas`]): the frame is laid out on the aspect-preserving canvas
/// that covers the output, and the output-sized window around
/// `(center_x, center_y)` is taken from it. Bilinear sampling with edge
/// clamping; an invalid output size yields an empty frame.
pub fn reframe_centered(
    src: &Frame,
    width: u32,
    height: u32,
    center_x: f64,
    center_y: f64,
) -> Frame {
    if checked_bgra_len(width, height).is_none() {
        return Frame {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
    }
    if width == src.width && height == src.height {
        return src.clone();
    }
    let mut out = Frame::filled(width, height, Rgba::BLACK);
    if src.width == 0 || src.height == 0 {
        return out;
    }
    let (cw, ch, ox, oy) = cover_canvas(src.width, src.height, width, height, center_x, center_y);
    let sx_per_canvas = src.width as f64 / cw as f64;
    let sy_per_canvas = src.height as f64 / ch as f64;
    for y in 0..height {
        for x in 0..width {
            let sx = ((ox + x) as f64 + 0.5) * sx_per_canvas;
            let sy = ((oy + y) as f64 + 0.5) * sy_per_canvas;
            if sx < 0.0 || sy < 0.0 || sx >= src.width as f64 || sy >= src.height as f64 {
                continue;
            }
            let sample = src.sample_bilinear(sx as f32, sy as f32);
            if sample.a <= 0.0 {
                continue;
            }
            out.set(
                x,
                y,
                crate::blend::composite_pixel(
                    Rgba::BLACK,
                    sample,
                    1.0,
                    crate::blend::BlendMode::Normal,
                ),
            );
        }
    }
    out
}

/// Scales a frame to a new size using `fit` placement (letterbox with black
/// or fill-crop), i.e. [`reframe`] with a black background.
pub fn scale_to_fit(src: &Frame, width: u32, height: u32, fit: FitMode) -> Frame {
    reframe(src, &ReframeSpec::new(width, height, fit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn aspect_parsing_and_output_sizes() {
        assert_eq!(parse_aspect("9:16"), Some((9.0, 16.0)));
        assert_eq!(parse_aspect("1x1"), Some((1.0, 1.0)));
        assert_eq!(parse_aspect("0:1"), None);
        assert_eq!(parse_aspect("abc"), None);
        // Vertical 9:16 from 1920x1080 → 1080x1920.
        assert_eq!(
            ReframeSpec::size_for_aspect(1920, 1080, "9:16"),
            Some((1080, 1920))
        );
        // Square 1:1 from 1920x1080 → 1080x1080 (short side kept).
        assert_eq!(
            ReframeSpec::size_for_aspect(1920, 1080, "1:1"),
            Some((1080, 1080))
        );
        assert_eq!(
            ReframeSpec::size_for_aspect(1080, 1920, "16:9"),
            Some((1920, 1080))
        );
        // Arbitrary aspect.
        assert_eq!(
            ReframeSpec::size_for_aspect(1920, 1080, "4:5"),
            Some((1080, 1350))
        );
        assert_eq!(
            ReframeSpec::size_for_aspect(1920, 1080, "21:9"),
            Some((2520, 1080))
        );
    }

    #[test]
    fn extreme_aspects_are_clamped_and_never_overflow() {
        // "1e10:1" is finite in f64 but would overflow u32 / allocate huge
        // frames if cast unchecked.
        let (w, h) = ReframeSpec::size_for_aspect(1920, 1080, "1e10:1").expect("clamped size");
        assert_eq!((w, h), (MAX_DIMENSION, 1080));
        let (w2, h2) = ReframeSpec::size_for_aspect(1920, 1080, "1:1e10").expect("clamped size");
        assert_eq!((w2, h2), (1080, MAX_DIMENSION));
        assert!(ReframeSpec::size_for_aspect(1920, 1080, "inf:1").is_none());
        assert!(ReframeSpec::size_for_aspect(1920, 1080, "0:1").is_none());
        // All results are even and within bounds.
        for aspect in ["1e30:1", "1:1e30", "100000:3"] {
            let (w, h) = ReframeSpec::size_for_aspect(1920, 1080, aspect).expect("size");
            assert!(
                w <= MAX_DIMENSION
                    && h <= MAX_DIMENSION
                    && w.is_multiple_of(2)
                    && h.is_multiple_of(2)
            );
        }
        // Reframe with an oversized spec yields an empty frame, not a panic.
        let src = Frame::filled(4, 4, Rgba::BLACK);
        let out = reframe(
            &src,
            &ReframeSpec::new(u32::MAX, u32::MAX, FitMode::Letterbox),
        );
        assert_eq!((out.width, out.height), (0, 0));
    }

    #[test]
    fn letterbox_adds_bars_and_keeps_the_whole_picture() {
        // 64x16 red picture into 32x32: fits as 32x8 centred at rows 12..20.
        let src = Frame::filled(64, 16, Rgba::new(1.0, 0.0, 0.0, 1.0));
        let out = reframe(&src, &ReframeSpec::new(32, 32, FitMode::Letterbox));
        assert_eq!(out.width, 32);
        assert_eq!(out.height, 32);
        let top = out.get(16, 0);
        assert!(
            close(top.r, 0.0) && close(top.a, 1.0),
            "top bar is background: {top:?}"
        );
        let middle = out.get(16, 16);
        assert!(
            close(middle.r, 1.0) && close(middle.g, 0.0),
            "centre is picture: {middle:?}"
        );
        let bottom = out.get(16, 31);
        assert!(close(bottom.r, 0.0));
    }

    #[test]
    fn fill_crops_the_overflow_centred() {
        // 64x16 picture with a red outer band and a blue centre 32x8 → filling
        // 32x32 crops to the central 16x16 source square, which is blue.
        let mut src = Frame::filled(64, 16, Rgba::new(1.0, 0.0, 0.0, 1.0));
        for y in 0..16 {
            for x in 16..48 {
                src.set(x, y, Rgba::new(0.0, 0.0, 1.0, 1.0));
            }
        }
        let out = reframe(&src, &ReframeSpec::new(32, 32, FitMode::Fill));
        assert_eq!((out.width, out.height), (32, 32));
        // Every output row maps into the central square (source y 0..16 → x 24..40).
        let centre = out.get(16, 16);
        assert!(
            close(centre.b, 1.0) && close(centre.r, 0.0),
            "fill crops into the blue centre: {centre:?}"
        );
        let corner = out.get(0, 0);
        assert!(
            close(corner.b, 1.0),
            "cropped square reaches corners: {corner:?}"
        );
        // Letterbox of the same source keeps the red sides: centre-left pixel is red.
        let lb = reframe(&src, &ReframeSpec::new(32, 32, FitMode::Letterbox));
        let side = lb.get(2, 16);
        assert!(
            close(side.r, 1.0) && close(side.b, 0.0),
            "letterbox keeps the red side: {side:?}"
        );
    }

    #[test]
    fn vertical_square_and_arbitrary_output_keep_frame_geometry() {
        // A solid teal 16:9 source into 9:16, 1:1 and 4:5 canvases.
        let src = Frame::filled(160, 90, Rgba::new(0.0, 0.6, 0.6, 1.0));
        for (aspect, expect) in [
            ("9:16", (90u32, 160u32)),
            ("1:1", (90, 90)),
            ("4:5", (90, 114)),
        ] {
            let (w, h) =
                ReframeSpec::size_for_aspect(src.width, src.height, aspect).expect("aspect");
            assert_eq!((w, h), expect, "{aspect}");
            let lb = reframe(&src, &ReframeSpec::new(w, h, FitMode::Letterbox));
            assert_eq!((lb.width, lb.height), expect);
            // Centre pixel is the picture colour.
            let c = lb.get(w / 2, h / 2);
            assert!(close(c.g, 0.6) && close(c.b, 0.6), "{aspect} centre: {c:?}");
            let fill = reframe(&src, &ReframeSpec::new(w, h, FitMode::Fill));
            assert_eq!((fill.width, fill.height), expect);
            let c = fill.get(w / 2, h / 2);
            assert!(
                close(c.g, 0.6) && close(c.b, 0.6),
                "{aspect} fill centre: {c:?}"
            );
        }
        // 9:16 letterbox of 16:9 has black bars above and below; fill has none.
        let vertical = reframe(&src, &ReframeSpec::new(90, 160, FitMode::Letterbox));
        assert!(close(vertical.get(45, 1).g, 0.0), "top bar black");
        assert!(close(vertical.get(45, 80).g, 0.6), "picture in the middle");
        let filled = reframe(&src, &ReframeSpec::new(90, 160, FitMode::Fill));
        assert!(close(filled.get(45, 1).g, 0.6), "fill covers the top");
    }

    #[test]
    fn identity_size_letterbox_is_unchanged() {
        let mut src = Frame::filled(8, 6, Rgba::new(0.2, 0.4, 0.6, 1.0));
        src.set(3, 2, Rgba::new(1.0, 0.0, 0.0, 1.0));
        let out = reframe(&src, &ReframeSpec::new(8, 6, FitMode::Letterbox));
        let diff = crate::frame::mean_abs_diff(&src, &out);
        assert!(diff < 1.0, "same-size reframe is near-identical: {diff}");
    }

    #[test]
    fn placement_matches_fit_math() {
        let p = fit_placement(1920, 1080, 1080, 1920, FitMode::Letterbox);
        assert!((p.width - 1080.0).abs() < 1e-3);
        assert!((p.height - 607.5).abs() < 1e-3);
        assert!((p.top - (1920.0 - 607.5) / 2.0).abs() < 1e-3);
        let f = fit_placement(1920, 1080, 1080, 1920, FitMode::Fill);
        assert!((f.height - 1920.0).abs() < 1e-3);
        assert!(f.left < 0.0, "fill overflows horizontally");
    }

    #[test]
    fn cover_canvas_matches_the_original_reframe_maths() {
        // 16:9 source into 9:16 output: canvas is (round(1920*16/9), 1920) = (3413, 1920).
        let (cw, ch, ox, oy) = cover_canvas(1920, 1080, 1080, 1920, 0.5, 0.5);
        assert_eq!((cw, ch), (3413, 1920));
        assert_eq!((ox, oy), (1167, 0));
        // Left/right anchors clamp.
        assert_eq!(cover_canvas(1920, 1080, 1080, 1920, 0.0, 0.5).2, 0);
        assert_eq!(
            cover_canvas(1920, 1080, 1080, 1920, 1.0, 0.5).2,
            3413 - 1080
        );
        // 9:16 source into square: canvas (1080, 1920), centred vertically.
        let (cw, ch, ox, oy) = cover_canvas(1080, 1920, 1080, 1080, 0.5, 0.5);
        assert_eq!((cw, ch, ox, oy), (1080, 1920, 0, 420));
        // Same aspect: canvas is the output size, no offset.
        assert_eq!(
            cover_canvas(1920, 1080, 1280, 720, 0.2, 0.8),
            (1280, 720, 0, 0)
        );
        // Out-of-range centers clamp.
        assert_eq!(
            cover_canvas(1920, 1080, 1080, 1920, 9.0, -9.0).2,
            3413 - 1080
        );
        assert_eq!(cover_canvas(1920, 1080, 1080, 1920, 9.0, -9.0).3, 0);
    }

    #[test]
    fn cover_canvas_agrees_with_the_export_crate() {
        // The export crate mirrors this maths for its plan messages; on the
        // shapes the app/editor use the two must agree exactly (threshold
        // 0.001, rounding, clamping).
        use editroom_export::{Reframe, Shape};
        let cases: &[(u32, u32, Shape, f64, f64)] = &[
            (1920, 1080, Shape::Vertical, 0.5, 0.5),
            (1920, 1080, Shape::Vertical, 0.0, 0.5),
            (1920, 1080, Shape::Vertical, 1.0, 0.5),
            (1920, 1080, Shape::Square, 0.5, 0.5),
            (1920, 1080, Shape::Portrait, 0.25, 0.75),
            (1080, 1920, Shape::Square, 0.5, 0.5),
            (
                1080,
                1920,
                Shape::Custom {
                    width: 16,
                    height: 9,
                },
                0.5,
                0.5,
            ),
            (
                1920,
                1080,
                Shape::Custom {
                    width: 1000,
                    height: 777,
                },
                0.3,
                0.6,
            ),
            (1920, 1080, Shape::Original, 0.5, 0.5),
            (1920, 1080, Shape::Vertical, 9.0, -9.0),
        ];
        for &(w, h, shape, cx, cy) in cases {
            let rf = Reframe {
                shape,
                height: None,
                center_x: cx,
                center_y: cy,
            };
            let (rw, rh) = rf.render_size(w, h);
            let from_export = rf.canvas_and_offset(w, h);
            let from_render = cover_canvas(w, h, rw, rh, cx, cy);
            assert_eq!(
                from_render, from_export,
                "cover_canvas vs export canvas_and_offset for {w}x{h} -> {rw}x{rh} centre ({cx},{cy})"
            );
        }
    }

    #[test]
    fn reframe_centered_window_matches_cover_canvas_geometry() {
        // A 16:9 frame with a blue box in the left quarter; cropping to square
        // keeps the middle 16x16 of a 64x16? Use a 64x36 frame into 36x36:
        // canvas = (round(36*64/36)=64, 36): same width, so centre crop x=14..50.
        let mut src = Frame::filled(64, 36, Rgba::new(1.0, 0.0, 0.0, 1.0));
        for y in 0..36 {
            for x in 0..16 {
                src.set(x, y, Rgba::new(0.0, 0.0, 1.0, 1.0));
            }
        }
        // Centre window x 14..50: includes blue columns 14,15 at its left edge.
        let out = reframe_centered(&src, 36, 36, 0.5, 0.5);
        assert_eq!((out.width, out.height), (36, 36));
        assert!(out.get(0, 10).b > 0.8, "left edge sees the blue box");
        assert!(out.get(3, 10).r > 0.8, "inside the window is red");
        // Anchor left: window x 0..36 is entirely blue/red from the start: x<16 blue.
        let left = reframe_centered(&src, 36, 36, 0.0, 0.5);
        assert!(left.get(5, 10).b > 0.8 && left.get(20, 10).r > 0.8);
    }

    #[test]
    fn reframe_centered_covers_and_crops_around_the_center() {
        // 64x16 red/green halves into a 16x16 square (cover): the middle of
        // the 64-wide picture is kept, left/right cropped away.
        let mut src = Frame::filled(64, 16, Rgba::new(1.0, 0.0, 0.0, 1.0));
        for y in 0..16 {
            for x in 32..64 {
                src.set(x, y, Rgba::new(0.0, 1.0, 0.0, 1.0));
            }
        }
        // Centred window covers x = 24..40 of the source: left half red,
        // right half green (the boundary at x=32 lands in the middle).
        let out = reframe_centered(&src, 16, 16, 0.5, 0.5);
        assert_eq!((out.width, out.height), (16, 16));
        assert!(close(out.get(2, 8).r, 1.0) || close(out.get(2, 8).g, 1.0));
        // Center shifted to the far left keeps only red; far right only green.
        let left = reframe_centered(&src, 16, 16, 0.0, 0.5);
        assert!(left.get(14, 8).r > 0.9 && left.get(14, 8).g < 0.1);
        let right = reframe_centered(&src, 16, 16, 1.0, 0.5);
        assert!(right.get(1, 8).g > 0.9 && right.get(1, 8).r < 0.1);
        // Identity size and uniform colour is exact (fast path).
        let flat = Frame::filled(8, 8, Rgba::new(0.2, 0.4, 0.6, 1.0));
        let same = reframe_centered(&flat, 8, 8, 0.5, 0.5);
        assert_eq!(same, flat);
        // Invalid sizes yield an empty frame.
        let bad = reframe_centered(&flat, 0, 8, 0.5, 0.5);
        assert_eq!((bad.width, bad.height), (0, 0));
    }
}

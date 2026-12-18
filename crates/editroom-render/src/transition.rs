//! Transitions and fades: dissolve, wipe (direction + soft edge) and
//! dip-to-black / fades with selectable curves (`linear`, `easeIn`,
//! `easeOut`, `smooth` — the original `FadeCurve`, `Project.swift:108–130`).
//!
//! Two layers' frames can be mixed directly with [`mix_transition`] at any
//! progress 0...1, or the compositor places a [`crate::spec::TransitionInstance`]
//! on the timeline and computes progress from its `[start, end]` interval.
//! Dissolve and wipe pin the incoming clip on top of the outgoing one as the
//! original `TimelineCompositor` does; dip-to-black sits across the cut
//! (outgoing fades out over the first half, incoming fades in over the second).

use crate::blend::{BlendMode, composite_pixel};
use crate::frame::{Frame, Rgba};

/// Maps fade progress (0 = silent/transparent, 1 = full) through the curve
/// (`FadeCurve.apply` in the original).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FadeCurve {
    #[default]
    Linear,
    /// Cubic ease-in (the original calls it "Exponential").
    EaseIn,
    /// Cubic ease-out (the original calls it "Logarithmic").
    EaseOut,
    /// Smoothstep S-curve.
    Smooth,
}

impl FadeCurve {
    pub const ALL: [FadeCurve; 4] = [
        FadeCurve::Linear,
        FadeCurve::EaseIn,
        FadeCurve::EaseOut,
        FadeCurve::Smooth,
    ];

    pub fn apply(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            FadeCurve::Linear => x,
            FadeCurve::EaseIn => x * x * x,
            FadeCurve::EaseOut => 1.0 - (1.0 - x) * (1.0 - x) * (1.0 - x),
            FadeCurve::Smooth => x * x * (3.0 - 2.0 * x),
        }
    }

    /// Parses the project's spellings (`linear`, `easeIn`, `ease_in`, `ease-in`,
    /// `easeOut`, `smooth`).
    pub fn from_key(key: &str) -> Option<FadeCurve> {
        let norm: String = key
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match norm.as_str() {
            "linear" => Some(FadeCurve::Linear),
            "easein" | "exponential" => Some(FadeCurve::EaseIn),
            "easeout" | "logarithmic" => Some(FadeCurve::EaseOut),
            "smooth" | "scurve" => Some(FadeCurve::Smooth),
            _ => None,
        }
    }
}

/// Which transition the original's `TransitionKind` names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransitionKind {
    /// Incoming clip fades in over the outgoing one.
    #[default]
    Dissolve,
    /// Outgoing fades to the background before the cut, incoming fades in after.
    DipToBlack,
    /// Incoming clip is revealed by a moving edge.
    Wipe,
}

impl TransitionKind {
    pub fn from_key(key: &str) -> Option<TransitionKind> {
        match key.trim().to_ascii_lowercase().replace('_', "").as_str() {
            "dissolve" => Some(TransitionKind::Dissolve),
            "diptoblack" => Some(TransitionKind::DipToBlack),
            "wipe" => Some(TransitionKind::Wipe),
            _ => None,
        }
    }
}

/// Direction of a wipe's edge (the side of the frame revealed first).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WipeDirection {
    #[default]
    LeftToRight,
    RightToLeft,
    TopToBottom,
    BottomToTop,
}

/// A wipe's shape: direction and soft edge as a fraction of the frame
/// dimension (0 = hard edge, 0.1 = a 10%-wide feathered edge).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WipeSpec {
    pub direction: WipeDirection,
    pub softness: f32,
}

/// What kind of transition and how it runs. `duration` is the nominal time in
/// seconds; a [`crate::spec::TransitionInstance`] carries the resolved
/// timeline span.
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionSpec {
    pub kind: TransitionKind,
    pub duration: f64,
    pub curve: FadeCurve,
    pub wipe: WipeSpec,
}

impl Default for TransitionSpec {
    fn default() -> Self {
        TransitionSpec {
            kind: TransitionKind::Dissolve,
            duration: 0.5,
            curve: FadeCurve::Linear,
            wipe: WipeSpec::default(),
        }
    }
}

/// Progress of `t` inside `[start, end]`, clamped to 0...1.
pub fn interval_progress(start: f64, end: f64, t: f64) -> f32 {
    if end <= start {
        return if t >= end { 1.0 } else { 0.0 };
    }
    ((t - start) / (end - start)).clamp(0.0, 1.0) as f32
}

/// How much of the incoming picture a wipe at `progress` reveals at pixel
/// `(x, y)` of a `width × height` frame (0...1).
pub fn wipe_coverage(
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    progress: f32,
    wipe: &WipeSpec,
) -> f32 {
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let (coordinate, extent) = match wipe.direction {
        WipeDirection::LeftToRight => (x as f32 + 0.5, w),
        WipeDirection::RightToLeft => (w - (x as f32 + 0.5), w),
        WipeDirection::TopToBottom => (y as f32 + 0.5, h),
        WipeDirection::BottomToTop => (h - (y as f32 + 0.5), h),
    };
    let p = progress.clamp(0.0, 1.0);
    let soft = wipe.softness.clamp(0.0, 0.95);
    if soft <= 1e-6 {
        if coordinate <= p * extent { 1.0 } else { 0.0 }
    } else {
        let edge = p * (1.0 + soft) * extent;
        let feather = soft * extent;
        let inner = edge - feather;
        if coordinate <= inner {
            1.0
        } else if coordinate >= edge {
            0.0
        } else {
            let t = (edge - coordinate) / feather;
            t * t * (3.0 - 2.0 * t)
        }
    }
}

/// Multiplies a frame's pixels by `amount` (and mixes toward `color` when
/// `color` is not black), leaving alpha as-is. Used for fades and dips.
pub fn fade_frame(frame: &Frame, amount: f32, color: Rgba) -> Frame {
    let k = amount.clamp(0.0, 1.0);
    let mut out = frame.clone();
    for chunk in out.data.as_chunks_mut::<4>().0 {
        let b = f32::from(chunk[0]) / 255.0;
        let g = f32::from(chunk[1]) / 255.0;
        let r = f32::from(chunk[2]) / 255.0;
        let [ob, og, or, oa] = Rgba::new(
            color.r + (r - color.r) * k,
            color.g + (g - color.g) * k,
            color.b + (b - color.b) * k,
            f32::from(chunk[3]) / 255.0,
        )
        .to_bgra_u8();
        chunk[0] = ob;
        chunk[1] = og;
        chunk[2] = or;
        chunk[3] = oa;
    }
    out
}

/// A frame faded from black: `amount` 0 is black, 1 is the frame.
pub fn fade_from_black(frame: &Frame, amount: f32) -> Frame {
    fade_frame(frame, amount, Rgba::BLACK)
}

/// A frame faded to black: `amount` 0 is black, 1 is the frame.
pub fn fade_to_black(frame: &Frame, amount: f32) -> Frame {
    fade_from_black(frame, amount)
}

fn check_same_size(a: &Frame, b: &Frame) -> bool {
    a.width == b.width && a.height == b.height
}

/// Dissolve: `progress` 0 is `from`, 1 is `to`; the incoming frame is drawn
/// over the outgoing one with opacity `curve.apply(progress)` (the original's
/// reveal edge multiplies the incoming layer's opacity).
pub fn mix_dissolve(from: &Frame, to: &Frame, progress: f32, curve: FadeCurve) -> Frame {
    let mut out = from.clone();
    if !check_same_size(from, to) {
        return out;
    }
    let opacity = curve.apply(progress.clamp(0.0, 1.0));
    composite_full(&mut out, to, opacity, BlendMode::Normal);
    out
}

/// Wipe: `to` is revealed over `from` from the wipe's starting edge; the
/// coverage mask follows `curve.apply(progress)` with the wipe's soft edge.
pub fn mix_wipe(
    from: &Frame,
    to: &Frame,
    progress: f32,
    curve: FadeCurve,
    wipe: &WipeSpec,
) -> Frame {
    let mut out = from.clone();
    if !check_same_size(from, to) {
        return out;
    }
    let p = curve.apply(progress.clamp(0.0, 1.0));
    let (w, h) = (out.width, out.height);
    for y in 0..h {
        for x in 0..w {
            let coverage = wipe_coverage(x, y, w, h, p, wipe);
            if coverage <= 0.0 {
                continue;
            }
            let base = out.get(x, y);
            let top = to.get(x, y);
            out.set(
                x,
                y,
                composite_pixel(base, top, coverage, BlendMode::Normal),
            );
        }
    }
    out
}

/// Dip to black: progress 0 is `from`, 0.5 is black, 1 is `to`. The outgoing
/// frame fades out over the first half and the incoming fades in over the
/// second (the original's conceal/reveal edges around the cut).
pub fn mix_dip_to_black(from: &Frame, to: &Frame, progress: f32, curve: FadeCurve) -> Frame {
    let p = progress.clamp(0.0, 1.0);
    if p < 0.5 {
        // Fade progress runs 0→1 over the first half; opacity is 1 - curve(p).
        let amount = 1.0 - curve.apply(p * 2.0);
        fade_frame(from, amount, Rgba::BLACK)
    } else if check_same_size(from, to) {
        let amount = curve.apply((p - 0.5) * 2.0);
        fade_frame(to, amount, Rgba::BLACK)
    } else {
        to.clone()
    }
}

/// Mixes two frames at `progress` (0...1) with the transition's kind and
/// curve. Dip-to-black's cut is the midpoint of the span.
pub fn mix_transition(from: &Frame, to: &Frame, progress: f32, spec: &TransitionSpec) -> Frame {
    match spec.kind {
        TransitionKind::Dissolve => mix_dissolve(from, to, progress, spec.curve),
        TransitionKind::DipToBlack => mix_dip_to_black(from, to, progress, spec.curve),
        TransitionKind::Wipe => mix_wipe(from, to, progress, spec.curve, &spec.wipe),
    }
}

/// Composites `top` (already canvas-sized) over `base` at opacity `opacity`
/// with a blend mode. Prefer [`Frame::composite_over`] for general use; this
/// is the shared helper for the mix functions.
pub(crate) fn composite_full(base: &mut Frame, top: &Frame, opacity: f32, mode: BlendMode) {
    if base.width != top.width || base.height != top.height {
        return;
    }
    for y in 0..base.height {
        for x in 0..base.width {
            let under = base.get(x, y);
            let over = top.get(x, y);
            base.set(x, y, composite_pixel(under, over, opacity, mode));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, r: f32, g: f32, b: f32) -> Frame {
        Frame::filled(w, h, Rgba::new(r, g, b, 1.0))
    }

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn fade_curves_have_expected_shapes() {
        assert_eq!(FadeCurve::Linear.apply(0.25), 0.25);
        assert!((FadeCurve::EaseIn.apply(0.5) - 0.125).abs() < 1e-6);
        assert!((FadeCurve::EaseOut.apply(0.5) - 0.875).abs() < 1e-6);
        assert!((FadeCurve::Smooth.apply(0.5) - 0.5).abs() < 1e-6);
        for curve in FadeCurve::ALL {
            assert_eq!(curve.apply(0.0), 0.0);
            assert_eq!(curve.apply(1.0), 1.0);
            assert_eq!(curve.apply(-1.0), 0.0, "clamped low");
            assert_eq!(curve.apply(2.0), 1.0, "clamped high");
            assert!(curve.apply(0.25) <= curve.apply(0.75));
        }
        assert_eq!(FadeCurve::from_key("easeIn"), Some(FadeCurve::EaseIn));
        assert_eq!(FadeCurve::from_key("ease_out"), Some(FadeCurve::EaseOut));
        assert_eq!(FadeCurve::from_key("S-Curve"), Some(FadeCurve::Smooth));
        assert_eq!(FadeCurve::from_key("bogus"), None);
    }

    #[test]
    fn dissolve_hits_zero_half_and_full() {
        let a = solid(4, 2, 1.0, 0.0, 0.0);
        let b = solid(4, 2, 0.0, 0.0, 1.0);
        let p0 = mix_dissolve(&a, &b, 0.0, FadeCurve::Linear);
        let p50 = mix_dissolve(&a, &b, 0.5, FadeCurve::Linear);
        let p100 = mix_dissolve(&a, &b, 1.0, FadeCurve::Linear);
        assert!(approx(p0.get(0, 0).r, 1.0) && approx(p0.get(0, 0).b, 0.0));
        assert!(
            approx(p50.get(0, 0).r, 0.5) && approx(p50.get(0, 0).b, 0.5),
            "{:?}",
            p50.get(0, 0)
        );
        assert!(approx(p100.get(0, 0).r, 0.0) && approx(p100.get(0, 0).b, 1.0));
        // Curve changes the midpoint: ease-in spends more of the span near `a`.
        let eased = mix_dissolve(&a, &b, 0.5, FadeCurve::EaseIn);
        assert!(
            eased.get(0, 0).r > 0.8,
            "ease-in midpoint near outgoing: {:?}",
            eased.get(0, 0)
        );
    }

    #[test]
    fn wipe_reveals_from_the_selected_edge_with_hard_and_soft_edges() {
        let a = solid(10, 4, 0.0, 0.0, 0.0);
        let b = solid(10, 4, 1.0, 1.0, 1.0);
        let wipe = WipeSpec {
            direction: WipeDirection::LeftToRight,
            softness: 0.0,
        };
        let p0 = mix_wipe(&a, &b, 0.0, FadeCurve::Linear, &wipe);
        let p50 = mix_wipe(&a, &b, 0.5, FadeCurve::Linear, &wipe);
        let p100 = mix_wipe(&a, &b, 1.0, FadeCurve::Linear, &wipe);
        assert!(approx(p0.get(0, 0).r, 0.0) && approx(p0.get(9, 0).r, 0.0));
        assert!(
            approx(p50.get(0, 0).r, 1.0) && approx(p50.get(9, 0).r, 0.0),
            "left half revealed"
        );
        assert!(approx(p100.get(9, 0).r, 1.0));
        // Right-to-left reveals the right half at 50%.
        let rtl = WipeSpec {
            direction: WipeDirection::RightToLeft,
            ..wipe
        };
        let r50 = mix_wipe(&a, &b, 0.5, FadeCurve::Linear, &rtl);
        assert!(approx(r50.get(9, 0).r, 1.0) && approx(r50.get(0, 0).r, 0.0));
        // Top-to-bottom and bottom-to-top.
        let t2b = WipeSpec {
            direction: WipeDirection::TopToBottom,
            ..wipe
        };
        let t50 = mix_wipe(&a, &b, 0.5, FadeCurve::Linear, &t2b);
        assert!(approx(t50.get(0, 0).r, 1.0) && approx(t50.get(0, 3).r, 0.0));
        let b2t = WipeSpec {
            direction: WipeDirection::BottomToTop,
            ..wipe
        };
        let b50 = mix_wipe(&a, &b, 0.5, FadeCurve::Linear, &b2t);
        assert!(approx(b50.get(0, 3).r, 1.0) && approx(b50.get(0, 0).r, 0.0));
        // Soft edge gives a partially covered column at the edge at 50%.
        let soft = WipeSpec {
            direction: WipeDirection::LeftToRight,
            softness: 0.4,
        };
        let s50 = mix_wipe(&a, &b, 0.5, FadeCurve::Linear, &soft);
        let partial = (0..10).any(|x| {
            let v = s50.get(x, 0).r;
            v > 0.05 && v < 0.95
        });
        assert!(partial, "soft edge yields intermediate coverage");
        assert!(approx(s50.get(0, 0).r, 1.0) && approx(s50.get(9, 0).r, 0.0));
    }

    #[test]
    fn dip_to_black_hits_black_at_half_with_curves() {
        let a = solid(4, 4, 0.8, 0.4, 0.2);
        let b = solid(4, 4, 0.2, 0.4, 0.8);
        let p0 = mix_dip_to_black(&a, &b, 0.0, FadeCurve::Linear);
        let p50 = mix_dip_to_black(&a, &b, 0.5, FadeCurve::Linear);
        let p100 = mix_dip_to_black(&a, &b, 1.0, FadeCurve::Linear);
        assert!(approx(p0.get(1, 1).r, 0.8));
        assert!(
            approx(p50.get(1, 1).r, 0.0)
                && approx(p50.get(1, 1).g, 0.0)
                && approx(p50.get(1, 1).b, 0.0)
        );
        assert!(approx(p100.get(1, 1).b, 0.8));
        // Quarter way: outgoing at linear 0.5.
        let q = mix_dip_to_black(&a, &b, 0.25, FadeCurve::Linear);
        assert!(approx(q.get(1, 1).r, 0.4), "{:?}", q.get(1, 1));
        // Ease-in keeps the outgoing brighter longer before the cut.
        let qe = mix_dip_to_black(&a, &b, 0.25, FadeCurve::EaseIn);
        assert!(qe.get(1, 1).r > q.get(1, 1).r);
    }

    #[test]
    fn fade_helpers_scale_toward_black() {
        let f = solid(2, 2, 0.8, 0.4, 0.2);
        let half = fade_to_black(&f, 0.5);
        assert!(approx(half.get(0, 0).r, 0.4) && approx(half.get(0, 0).b, 0.1));
        let full = fade_from_black(&f, 1.0);
        assert_eq!(full, f);
        let zero = fade_from_black(&f, 0.0);
        assert!(approx(zero.get(0, 0).r, 0.0));
    }

    #[test]
    fn interval_progress_maps_timeline_to_zero_one() {
        assert_eq!(interval_progress(1.0, 2.0, 0.5), 0.0);
        assert_eq!(interval_progress(1.0, 2.0, 1.5), 0.5);
        assert_eq!(interval_progress(1.0, 2.0, 2.0), 1.0);
        assert_eq!(interval_progress(1.0, 2.0, 9.0), 1.0);
        assert_eq!(interval_progress(1.0, 1.0, 0.5), 0.0);
        assert_eq!(interval_progress(1.0, 1.0, 1.5), 1.0);
    }

    #[test]
    fn alpha_aware_compositing_blends_transparent_overlays() {
        let base = Rgba::new(0.0, 0.0, 1.0, 1.0);
        let overlay = Rgba::new(1.0, 0.0, 0.0, 0.5);
        let out = composite_pixel(base, overlay, 1.0, BlendMode::Normal);
        assert!(approx(out.r, 0.5) && approx(out.b, 0.5) && approx(out.a, 1.0));
        // Opacity multiplies alpha: 50% overlay at 50% opacity is 25% red.
        let quarter = composite_pixel(base, overlay, 0.5, BlendMode::Normal);
        assert!(approx(quarter.r, 0.25) && approx(quarter.b, 0.75));
        // Multiply blend on opaque base.
        let multiplied = composite_pixel(
            Rgba::new(0.5, 0.5, 0.5, 1.0),
            Rgba::new(0.5, 0.5, 0.5, 1.0),
            1.0,
            BlendMode::Multiply,
        );
        assert!(approx(multiplied.r, 0.25));
    }
}

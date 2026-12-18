//! The orange playhead: the flag on the ruler and the 1pt line down through
//! the tracks, one closed accent shape (`PlayheadView`, TimelineCanvas.swift:
//! 19–44, ported to GPUI paths).

use gpui::{PathBuilder, Pixels, Point, Window, px};

use crate::theme;

/// Total width the flag spans (16pt, `PlayheadView.width`).
pub const WIDTH: f32 = 16.0;

/// Draws the flag + line on the ruler: cap from y 5, shoulders at 13, tip at
/// 19, stem 1pt to `bottom`. One closed path with the stem running out of the
/// tip, like `PlayheadView.draw`.
pub fn paint_flag(window: &mut Window, center_x: Pixels, top: Pixels, bottom: Pixels) {
    let mid = center_x;
    let l = mid - px(5.5);
    let r = mid + px(5.5);
    let top_y = top + px(5.0);
    let shoulder = top + px(13.0);
    let tip = top + px(19.0);
    let rad = px(3.0);
    let mut b = PathBuilder::fill();
    // Rounded top corners, then the shoulders narrowing to the tip the stem
    // runs out of (y is down, so clockwise corners sweep = true).
    b.move_to(gpui::point(l + rad, top_y));
    b.line_to(gpui::point(r - rad, top_y));
    b.arc_to(
        gpui::point(rad, rad),
        px(0.0),
        false,
        true,
        gpui::point(r, top_y + rad),
    );
    b.line_to(gpui::point(r, shoulder));
    b.line_to(gpui::point(mid + px(0.5), tip));
    b.line_to(gpui::point(mid + px(0.5), bottom));
    b.line_to(gpui::point(mid - px(0.5), bottom));
    b.line_to(gpui::point(mid - px(0.5), tip));
    b.line_to(gpui::point(l, shoulder));
    b.line_to(gpui::point(l, top_y + rad));
    b.arc_to(
        gpui::point(rad, rad),
        px(0.0),
        false,
        true,
        gpui::point(l + rad, top_y),
    );
    b.close();
    if let Ok(path) = b.build() {
        window.paint_path(path, theme::c(theme::DARK.accent));
    }
}

/// Just the 1pt stem, for the lanes canvas (below the ruler).
pub fn paint_line(window: &mut Window, center_x: Pixels, top: Pixels, bottom: Pixels) {
    let x = f32::from(center_x).round();
    window.paint_quad(gpui::quad(
        gpui::Bounds {
            origin: gpui::point(px(x - 0.5), top),
            size: gpui::size(px(1.0), bottom - top),
        },
        gpui::Corners::default(),
        theme::c(theme::DARK.accent),
        gpui::Edges::default(),
        gpui::transparent_black(),
        gpui::BorderStyle::default(),
    ));
}

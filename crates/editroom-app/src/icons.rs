//! The app's own line icons — a port of `LineIcon` (Theme.swift:304–377): a
//! 16-point grid, one 1.3-point round stroke, so they read as one family.
//! Icons the original takes from SF Symbols (transport, chevrons) are drawn
//! here in the same style instead of shipping an icon font.

use gpui::{
    LineCap, LineJoin, PathBuilder, PathStyle, Point, StrokeOptions, Window, canvas, div,
    prelude::*, px,
};

/// Stroke width every icon uses (`StrokeStyle(lineWidth: 1.3)`).
const STROKE: f32 = 1.3;

/// One line icon: paths are ported 1:1 from `LineIcon.path(in:)`. The set is
/// the family the app uses across Stages A and B (trash, plus, the exit
/// full-screen twin land with their interactions).
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Cursor,
    Scissors,
    Import,
    Eye,
    EyeSlash,
    Lock,
    Repeat,
    Fit,
    Fullscreen,
    ExitFullscreen,
    Trash,
    Search,
    Plus,
    ChevronDown,
    /// The inspector's film-clip glyph (`film`).
    Film,
    /// Title clip glyph ("Aa" is drawn as text where the original does).
    Text,
    /// Solid clip glyph: a 16:9 frame filled (`SolidIcon`, Theme.swift:421).
    Solid,
    /// Transport glyphs, drawn filled like the mock's SVGs.
    ToStart,
    ToEnd,
    StepBack,
    StepForward,
    Play,
    Pause,
    /// The "ducks under" arrow beside an audio track's label.
    ArrowDown,
    /// Inspector glyphs: sun (Exposure), half circle (Contrast), drop
    /// (Saturate), thermometer (Temp), brush (Tint), the fade arrows
    /// ("→|" and "|→") and the straight fade curve.
    Sun,
    Contrast,
    Drop,
    Thermometer,
    Brush,
    FadeIn,
    FadeOut,
    Curve,
    /// The falling fade curve (fade-out dropdowns).
    CurveDown,
    /// The Magic wand in the title bar.
    Wand,
    /// The inspector's caption-bubble glyph (`captions.bubble`).
    Captions,
}

/// A stroke builder with the family's round caps and joins.
fn stroke_builder(width: f32) -> PathBuilder {
    let mut b = PathBuilder::stroke(px(width));
    b.style = PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    });
    b
}

/// A fill builder for the solid glyphs.
fn fill_builder() -> PathBuilder {
    PathBuilder::fill()
}

/// Paints a closed polygon.
fn polygon(b: &mut PathBuilder, points: &[Point<gpui::Pixels>]) {
    b.add_polygon(points, true);
}

/// A stroked circle on the 16-grid.
fn ring(
    center: Point<gpui::Pixels>,
    radius: f32,
    stroke_width: f32,
    color: gpui::Hsla,
    window: &mut Window,
) {
    let mut b = stroke_builder(stroke_width);
    let r = px(radius);
    b.move_to(gpui::point(center.x + r, center.y));
    b.arc_to(
        gpui::point(r, r),
        px(0.0),
        false,
        false,
        gpui::point(center.x - r, center.y),
    );
    b.arc_to(
        gpui::point(r, r),
        px(0.0),
        false,
        false,
        gpui::point(center.x + r, center.y),
    );
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

/// A filled polygon.
fn filled(points: &[Point<gpui::Pixels>], color: gpui::Hsla, window: &mut Window) {
    let mut b = fill_builder();
    polygon(&mut b, points);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

/// Renders the icon as a canvas of the glyph's natural size.
pub fn icon(name: Icon, size: f32, color: gpui::Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size))
        .h(px(size))
        .child(
            canvas(
                move |_bounds, _window, _cx| (),
                move |bounds, (), window, _cx| {
                    paint_icon(name, bounds, color, window);
                },
            )
            // The canvas lays out like any element: without an explicit size
            // it collapses to 0×0 and paints nothing.
            .size_full(),
        )
        .into_element()
}

/// The icon itself, drawn inside its canvas bounds on the 16-grid.
fn paint_icon(
    name: Icon,
    bounds: gpui::Bounds<gpui::Pixels>,
    color: gpui::Hsla,
    window: &mut Window,
) {
    let size = f32::from(bounds.size.height.min(bounds.size.width));
    let s = size / 16.0;
    let p = |x: f32, y: f32| -> Point<gpui::Pixels> {
        gpui::point(bounds.left() + px(x * s), bounds.top() + px(y * s))
    };
    match name {
        Icon::Cursor => {
            // Theme.swift:319–321.
            let mut b = stroke_builder(STROKE * s);
            polygon(
                &mut b,
                &[
                    p(3.0, 2.0),
                    p(13.0, 8.2),
                    p(8.6, 9.1),
                    p(11.1, 13.5),
                    p(9.5, 14.4),
                    p(7.0, 10.0),
                    p(3.6, 12.0),
                ],
            );
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Scissors => {
            // Theme.swift:322–326: two rings and two blades.
            ring(p(4.0, 12.0), 2.3 * s, STROKE * s, color, window);
            ring(p(12.0, 12.0), 2.3 * s, STROKE * s, color, window);
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(5.6, 10.4));
            b.line_to(p(13.0, 2.0));
            b.move_to(p(10.4, 10.4));
            b.line_to(p(3.0, 2.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Import => {
            // square.and.arrow.down, Theme.swift:330–337 (1.4 stroke).
            let mut b = stroke_builder(1.4 * s);
            b.move_to(p(8.0, 1.5));
            b.line_to(p(8.0, 10.0));
            b.move_to(p(5.0, 7.0));
            b.line_to(p(8.0, 10.0));
            b.line_to(p(11.0, 7.0));
            b.move_to(p(3.0, 9.5));
            b.line_to(p(3.0, 12.5));
            b.curve_to(p(4.5, 14.0), p(3.0, 14.0));
            b.line_to(p(11.5, 14.0));
            b.curve_to(p(13.0, 12.5), p(13.0, 14.0));
            b.line_to(p(13.0, 9.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Eye | Icon::EyeSlash => {
            // Theme.swift:338–343.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(1.5, 8.0));
            b.curve_to(p(14.5, 8.0), p(8.0, 1.0));
            b.curve_to(p(1.5, 8.0), p(8.0, 15.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
            ring(p(8.0, 8.0), 2.0 * s, STROKE * s, color, window);
            if name == Icon::EyeSlash {
                let mut b = stroke_builder(STROKE * s);
                b.move_to(p(2.5, 13.5));
                b.line_to(p(13.5, 2.5));
                if let Ok(path) = b.build() {
                    window.paint_path(path, color);
                }
            }
        }
        Icon::Lock => {
            // Theme.swift:344–348: rounded body + shackle arc.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(3.2, 8.0));
            b.line_to(p(3.2, 13.3));
            b.line_to(p(12.8, 13.3));
            b.line_to(p(12.8, 8.0));
            b.close();
            b.move_to(p(5.2, 7.0));
            b.line_to(p(5.2, 5.0));
            b.arc_to(
                gpui::point(px(2.8 * s), px(2.8 * s)),
                px(0.0),
                false,
                true,
                p(10.8, 5.0),
            );
            b.line_to(p(10.8, 7.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Repeat => {
            // Theme.swift:349–357.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(2.0, 7.0));
            b.line_to(p(2.0, 6.0));
            b.curve_to(p(4.5, 3.5), p(2.0, 3.5));
            b.line_to(p(13.0, 3.5));
            b.move_to(p(11.0, 1.5));
            b.line_to(p(13.0, 3.5));
            b.line_to(p(11.0, 5.5));
            b.move_to(p(14.0, 9.0));
            b.line_to(p(14.0, 10.0));
            b.curve_to(p(11.5, 12.5), p(14.0, 12.5));
            b.line_to(p(3.0, 12.5));
            b.move_to(p(5.0, 14.5));
            b.line_to(p(3.0, 12.5));
            b.line_to(p(5.0, 10.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Fit => {
            // arrow.left.and.right, Theme.swift:358–361.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(1.5, 8.0));
            b.line_to(p(14.5, 8.0));
            b.move_to(p(4.5, 5.0));
            b.line_to(p(1.5, 8.0));
            b.line_to(p(4.5, 11.0));
            b.move_to(p(11.5, 5.0));
            b.line_to(p(14.5, 8.0));
            b.line_to(p(11.5, 11.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Fullscreen => {
            // arrow.up.left.and.arrow.down.right, Theme.swift:362–364.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(2.0, 6.0));
            b.line_to(p(2.0, 2.0));
            b.line_to(p(6.0, 2.0));
            b.move_to(p(2.0, 2.0));
            b.line_to(p(6.5, 6.5));
            b.move_to(p(14.0, 10.0));
            b.line_to(p(14.0, 14.0));
            b.line_to(p(10.0, 14.0));
            b.move_to(p(14.0, 14.0));
            b.line_to(p(9.5, 9.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::ExitFullscreen => {
            // arrow.down.right.and.arrow.up.left, Theme.swift:365–367.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(6.5, 2.5));
            b.line_to(p(6.5, 6.5));
            b.line_to(p(2.5, 6.5));
            b.move_to(p(2.0, 2.0));
            b.line_to(p(6.5, 6.5));
            b.move_to(p(9.5, 13.5));
            b.line_to(p(9.5, 9.5));
            b.line_to(p(13.5, 9.5));
            b.move_to(p(14.0, 14.0));
            b.line_to(p(9.5, 9.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Trash => {
            // Theme.swift:368–371.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(2.5, 4.5));
            b.line_to(p(13.5, 4.5));
            b.move_to(p(6.0, 4.5));
            b.line_to(p(6.0, 3.0));
            b.line_to(p(10.0, 3.0));
            b.line_to(p(10.0, 4.5));
            b.move_to(p(4.0, 4.5));
            b.line_to(p(4.7, 13.5));
            b.line_to(p(11.3, 13.5));
            b.line_to(p(12.0, 4.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Search => {
            // Mock's magnifier: circle + handle, 1.4 stroke.
            ring(p(5.6, 5.6), 3.6 * s, 1.4 * s, color, window);
            let mut b = stroke_builder(1.4 * s);
            b.move_to(p(8.4, 8.4));
            b.line_to(p(13.4, 13.4));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Plus => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(8.0, 2.5));
            b.line_to(p(8.0, 13.5));
            b.move_to(p(2.5, 8.0));
            b.line_to(p(13.5, 8.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::ChevronDown => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(4.5, 6.5));
            b.line_to(p(8.0, 10.0));
            b.line_to(p(11.5, 6.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Film => {
            // The inspector's film glyph: frame + sprocket marks.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(1.5, 3.0));
            b.line_to(p(14.5, 3.0));
            b.line_to(p(14.5, 13.0));
            b.line_to(p(1.5, 13.0));
            b.close();
            b.move_to(p(4.5, 3.0));
            b.line_to(p(4.5, 6.0));
            b.line_to(p(1.5, 6.0));
            b.move_to(p(4.5, 6.0));
            b.line_to(p(4.5, 13.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Text => {
            // TextFrameIcon (Theme.swift:402): T inside the solid's frame.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(1.0, 1.0));
            b.line_to(p(15.0, 1.0));
            b.line_to(p(15.0, 12.0));
            b.line_to(p(1.0, 12.0));
            b.close();
            b.move_to(p(5.0, 4.0));
            b.line_to(p(11.0, 4.0));
            b.move_to(p(8.0, 4.0));
            b.line_to(p(8.0, 9.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Captions => {
            // captions.bubble: a speech bubble with two lines of words.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(2.0, 2.5));
            b.line_to(p(14.0, 2.5));
            b.line_to(p(14.0, 10.5));
            b.line_to(p(8.0, 10.5));
            b.line_to(p(5.5, 13.5));
            b.line_to(p(5.5, 10.5));
            b.line_to(p(2.0, 10.5));
            b.close();
            b.move_to(p(4.5, 5.5));
            b.line_to(p(11.5, 5.5));
            b.move_to(p(4.5, 8.0));
            b.line_to(p(9.5, 8.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Solid => {
            // SolidIcon (Theme.swift:421): 16:9 frame + filled inner rect.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(0.7, 0.7));
            b.line_to(p(15.3, 0.7));
            b.line_to(p(15.3, 11.3));
            b.line_to(p(0.7, 11.3));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
            filled(
                &[p(3.3, 3.3), p(13.7, 3.3), p(13.7, 8.7), p(3.3, 8.7)],
                color,
                window,
            );
        }
        Icon::ToStart => {
            // Mock: |◀ (bar left, triangle pointing left).
            filled(
                &[p(1.5, 2.5), p(3.5, 2.5), p(3.5, 13.5), p(1.5, 13.5)],
                color,
                window,
            );
            filled(&[p(13.0, 1.5), p(13.0, 14.5), p(3.0, 8.0)], color, window);
        }
        Icon::ToEnd => {
            filled(
                &[p(12.5, 2.5), p(14.5, 2.5), p(14.5, 13.5), p(12.5, 13.5)],
                color,
                window,
            );
            filled(&[p(3.0, 1.5), p(3.0, 14.5), p(13.0, 8.0)], color, window);
        }
        Icon::StepBack => {
            filled(&[p(8.0, 1.5), p(8.0, 14.5), p(2.0, 8.0)], color, window);
            filled(
                &[p(11.0, 2.5), p(13.0, 2.5), p(13.0, 13.5), p(11.0, 13.5)],
                color,
                window,
            );
        }
        Icon::StepForward => {
            filled(&[p(8.0, 1.5), p(8.0, 14.5), p(14.0, 8.0)], color, window);
            filled(
                &[p(3.0, 2.5), p(5.0, 2.5), p(5.0, 13.5), p(3.0, 13.5)],
                color,
                window,
            );
        }
        Icon::Play => {
            filled(&[p(2.5, 2.0), p(2.5, 14.0), p(13.5, 8.0)], color, window);
        }
        Icon::Pause => {
            filled(
                &[p(3.0, 2.0), p(6.0, 2.0), p(6.0, 14.0), p(3.0, 14.0)],
                color,
                window,
            );
            filled(
                &[p(10.0, 2.0), p(13.0, 2.0), p(13.0, 14.0), p(10.0, 14.0)],
                color,
                window,
            );
        }
        Icon::ArrowDown => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(8.0, 2.0));
            b.line_to(p(8.0, 13.0));
            b.move_to(p(4.0, 9.5));
            b.line_to(p(8.0, 13.5));
            b.line_to(p(12.0, 9.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Sun => {
            // Exposure: a small disc with rays.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(8.0, 5.0));
            b.arc_to(
                gpui::point(px(3.0 * s), px(3.0 * s)),
                px(0.0),
                false,
                false,
                p(8.0, 11.0),
            );
            b.arc_to(
                gpui::point(px(3.0 * s), px(3.0 * s)),
                px(0.0),
                false,
                false,
                p(8.0, 5.0),
            );
            b.move_to(p(8.0, 1.0));
            b.line_to(p(8.0, 2.5));
            b.move_to(p(8.0, 13.5));
            b.line_to(p(8.0, 15.0));
            b.move_to(p(1.0, 8.0));
            b.line_to(p(2.5, 8.0));
            b.move_to(p(13.5, 8.0));
            b.line_to(p(15.0, 8.0));
            b.move_to(p(3.0, 3.0));
            b.line_to(p(4.2, 4.2));
            b.move_to(p(11.8, 11.8));
            b.line_to(p(13.0, 13.0));
            b.move_to(p(13.0, 3.0));
            b.line_to(p(11.8, 4.2));
            b.move_to(p(4.2, 11.8));
            b.line_to(p(3.0, 13.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Contrast => {
            // A stroked circle with its right half filled.
            ring(p(8.0, 8.0), 6.5 * s, STROKE * s, color, window);
            let mut half = fill_builder();
            half.move_to(p(8.0, 1.5));
            half.arc_to(
                gpui::point(px(6.5 * s), px(6.5 * s)),
                px(0.0),
                false,
                true,
                p(8.0, 14.5),
            );
            half.close();
            if let Ok(path) = half.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Drop => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(8.0, 1.5));
            b.curve_to(p(12.5, 7.0), p(10.5, 3.5));
            b.curve_to(p(12.5, 11.0), p(12.0, 8.5));
            b.arc_to(
                gpui::point(px(4.5 * s), px(4.5 * s)),
                px(0.0),
                false,
                false,
                p(8.0, 1.5),
            );
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Thermometer => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(6.5, 9.0));
            b.line_to(p(6.5, 3.0));
            b.arc_to(
                gpui::point(px(1.5 * s), px(1.5 * s)),
                px(0.0),
                false,
                true,
                p(9.5, 3.0),
            );
            b.line_to(p(9.5, 9.0));
            b.arc_to(
                gpui::point(px(3.0 * s), px(3.0 * s)),
                px(0.0),
                false,
                true,
                p(6.5, 9.0),
            );
            filled(
                &[p(7.4, 8.0), p(8.6, 8.0), p(8.6, 11.0), p(7.4, 11.0)],
                color,
                window,
            );
            filled(
                &[p(6.2, 11.0), p(9.8, 11.0), p(9.8, 12.6), p(6.2, 12.6)],
                color,
                window,
            );
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Brush => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(11.0, 1.5));
            b.line_to(p(14.5, 5.0));
            b.line_to(p(7.5, 12.0));
            b.line_to(p(4.0, 8.5));
            b.close();
            b.move_to(p(4.0, 8.5));
            b.curve_to(p(1.5, 13.0), p(3.0, 12.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::FadeIn => {
            // "→|": an arrow into a wall.
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(1.5, 8.0));
            b.line_to(p(10.0, 8.0));
            b.move_to(p(7.0, 5.0));
            b.line_to(p(10.0, 8.0));
            b.line_to(p(7.0, 11.0));
            b.move_to(p(13.0, 2.5));
            b.line_to(p(13.0, 13.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::FadeOut => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(6.0, 8.0));
            b.line_to(p(14.5, 8.0));
            b.move_to(p(11.5, 5.0));
            b.line_to(p(14.5, 8.0));
            b.line_to(p(11.5, 11.0));
            b.move_to(p(3.0, 2.5));
            b.line_to(p(3.0, 13.5));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Curve => {
            // The straight fade-in curve glyph (rising left to right).
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(2.0, 13.0));
            b.line_to(p(14.0, 3.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::CurveDown => {
            // The straight fade-out curve glyph (falling left to right).
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(2.0, 3.0));
            b.line_to(p(14.0, 13.0));
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        Icon::Wand => {
            let mut b = stroke_builder(STROKE * s);
            b.move_to(p(3.0, 13.0));
            b.line_to(p(10.5, 5.5));
            b.move_to(p(12.0, 2.0));
            b.line_to(p(12.4, 3.6));
            b.line_to(p(14.0, 4.0));
            b.line_to(p(12.4, 4.4));
            b.line_to(p(12.0, 6.0));
            b.line_to(p(11.6, 4.4));
            b.line_to(p(10.0, 4.0));
            b.line_to(p(11.6, 3.6));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
            filled(
                &[p(2.0, 2.0), p(3.0, 2.0), p(3.0, 3.0), p(2.0, 3.0)],
                color,
                window,
            );
            filled(
                &[p(4.5, 1.0), p(5.5, 1.0), p(5.5, 2.0), p(4.5, 2.0)],
                color,
                window,
            );
        }
    }
}

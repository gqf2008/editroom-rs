//! The ruler (26pt): panel fill, ticks and mono labels chosen by the zoom,
//! marker flags, and the playhead's flag. Ports `drawRuler`
//! (TimelineCanvas.swift:1721–1780) at the mock's look.

use gpui::{Bounds, Pixels, Window, div, prelude::*, px};

use crate::theme;
use crate::timeline::geometry::{XMap, ruler_step, short_time};
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

fn bounds_at(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds {
        origin: gpui::point(px(x), px(y)),
        size: gpui::size(px(w), px(h)),
    }
}

/// What the ruler canvas paints: the mapping and the markers.
pub struct RulerContent {
    pub map: XMap,
    pub markers: Vec<crate::view_model::MarkerView>,
    pub playhead: f64,
}

/// The 26pt ruler row element.
pub fn ruler_canvas(content: RulerContent) -> impl IntoElement {
    widgets::canvas_of(move |bounds, window, cx| {
        paint_ruler(bounds, &content, window, cx);
    })
    .h(px(theme::RULER_HEIGHT))
    .w_full()
}

/// The ruler's painting, shared by `ruler_canvas` and the panel.
pub fn paint_ruler(
    bounds: Bounds<gpui::Pixels>,
    content: &RulerContent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    // Panel fill + the hairline along its bottom edge.
    window.paint_quad(gpui::fill(bounds, rgb(theme::DARK.panel)));
    window.paint_quad(gpui::fill(
        Bounds {
            origin: gpui::point(bounds.left(), bounds.bottom() - px(1.0)),
            size: gpui::size(bounds.size.width, px(1.0)),
        },
        theme::ink(theme::DARK.stroke_alpha),
    ));

    let left = f32::from(bounds.left());
    let top = f32::from(bounds.top());
    let width = f32::from(bounds.size.width);
    let (major, subdivisions) = ruler_step(content.map.pps);
    let t0 = content.map.time(0.0);
    let t1 = content.map.time(width);
    let mut k = t0 / major;
    k = k.floor();
    loop {
        let t = k * major;
        if t > t1 {
            break;
        }
        let x = left + content.map.x(t);
        if t >= 0.0 {
            // The major tick: 8pt tall, brighter.
            window.paint_quad(gpui::fill(
                bounds_at(x, top + 17.0, 1.0, 8.0),
                theme::ink(0.28),
            ));
            widgets::paint_text(
                window,
                cx,
                &short_time(t),
                gpui::point(px(x + 5.0), px(top + 5.0)),
                10.0,
                true,
                gpui::FontWeight::NORMAL,
                rgb(theme::DARK.text_faint),
            );
        }
        // Subdivisions: 4pt faint ticks between majors.
        if subdivisions > 1 {
            for j in 1..subdivisions {
                let mt = t + major * j as f64 / subdivisions as f64;
                if mt >= 0.0 {
                    let mx = left + content.map.x(mt);
                    window.paint_quad(gpui::fill(
                        bounds_at(mx, top + 21.0, 1.0, 4.0),
                        theme::ink(0.13),
                    ));
                }
            }
        }
        k += 1.0;
    }

    // Markers: coloured flag on the ruler; the faint line through the
    // tracks is the lanes canvas's job.
    for m in &content.markers {
        let mx = left + content.map.x(m.time).round();
        let color = rgb(m.color);
        // A 1pt colour bar and the little pennant (drawRuler's marker).
        window.paint_quad(gpui::fill(bounds_at(mx, top + 4.0, 1.0, 19.0), color));
        let mut b = gpui::PathBuilder::fill();
        b.move_to(gpui::point(px(mx), px(top + 4.0)));
        b.line_to(gpui::point(px(mx + 8.0), px(top + 4.0)));
        b.line_to(gpui::point(px(mx + 6.0), px(top + 8.0)));
        b.line_to(gpui::point(px(mx + 8.0), px(top + 12.0)));
        b.line_to(gpui::point(px(mx), px(top + 12.0)));
        b.close();
        if let Ok(path) = b.build() {
            window.paint_path(path, color);
        }
        widgets::paint_text(
            window,
            cx,
            &m.name,
            gpui::point(px(mx + 11.0), px(top + 5.0)),
            10.0,
            true,
            gpui::FontWeight::MEDIUM,
            rgb(theme::DARK.text).opacity(0.92),
        );
    }

    // The playhead's flag, stem running into the lanes' line.
    let playhead_x = left + content.map.x(content.playhead);
    crate::timeline::playhead::paint_flag(window, px(playhead_x), px(top), bounds.bottom());
}

/// The horizontal zoom bar under the lanes (ZoomScrollBar's look): a panel
/// slot with the thumb showing what's on screen.
pub fn h_scroll_canvas(visible: f64, total: f64, scroll: f64) -> impl IntoElement {
    widgets::canvas_of(move |bounds, window, _cx| {
        window.paint_quad(gpui::fill(bounds, rgb(theme::DARK.panel)));
        let w = f32::from(bounds.size.width);
        let fraction = if total > 0.0 {
            (visible / total).clamp(0.02, 1.0)
        } else {
            1.0
        };
        let len = (w * fraction as f32).max(60.0).min(w);
        let start = if total > visible {
            ((scroll / (total - visible)) as f32 * (w - len)).clamp(0.0, w - len)
        } else {
            0.0
        };
        window.paint_quad(gpui::quad(
            Bounds {
                origin: gpui::point(bounds.left() + px(start), bounds.top() + px(3.0)),
                size: gpui::size(px(len), px(8.0)),
            },
            gpui::Corners::from(px(4.0)),
            rgb(0x2C2C2C),
            gpui::Edges::default(),
            gpui::transparent_black(),
            gpui::BorderStyle::default(),
        ));
    })
    .h(px(theme::RANGE_BAR_THICKNESS))
    .w_full()
}

/// The vertical row-zoom bar beside the lanes.
pub fn v_scroll_canvas(visible: f32, content: f32, scroll: f32) -> impl IntoElement {
    widgets::canvas_of(move |bounds, window, _cx| {
        window.paint_quad(gpui::fill(bounds, rgb(theme::DARK.panel)));
        let h = f32::from(bounds.size.height);
        let fraction = if content > 0.0 {
            (visible / content).clamp(0.05, 1.0)
        } else {
            1.0
        };
        let len = h * fraction;
        let start = if content > visible {
            ((scroll / (content - visible)) as f32 * (h - len)).clamp(0.0, h - len)
        } else {
            0.0
        };
        window.paint_quad(gpui::quad(
            Bounds {
                origin: gpui::point(bounds.left() + px(3.0), bounds.top() + px(start)),
                size: gpui::size(px(8.0), px(len)),
            },
            gpui::Corners::from(px(4.0)),
            rgb(0x2C2C2C),
            gpui::Edges::default(),
            gpui::transparent_black(),
            gpui::BorderStyle::default(),
        ));
    })
    .h_full()
    .w(px(theme::RANGE_BAR_THICKNESS))
}

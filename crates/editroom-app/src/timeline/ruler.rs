//! The ruler (26pt): panel fill, ticks and mono labels chosen by the zoom,
//! marker flags, and the playhead's flag. Ports `drawRuler`
//! (TimelineCanvas.swift:1721–1780) at the mock's look.

use gpui::{Bounds, Pixels, Window, prelude::*, px};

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
    /// The skimmer time while skimming (`None` when not skimming).
    pub skim: Option<f64>,
}

/// The ruler's tick plan for a map and a canvas width: `(first major k,
/// major step in seconds, subdivisions)`. `None` when the mapping is
/// degenerate — `pps <= 0` or non-finite, a non-positive width, or a
/// non-finite time range. Without this guard a zero-width window makes
/// `time(width)` NaN and `t > t1` never true, so the tick loop never ends.
pub(crate) fn tick_plan(map: &XMap, width: f32) -> Option<(f64, f64, usize)> {
    if !(map.pps.is_finite() && map.pps > 0.0) || !width.is_finite() || width <= 0.0 {
        return None;
    }
    let (major, subdivisions) = ruler_step(map.pps);
    // A major tick narrower than a pixel would loop over more ticks than the
    // canvas has pixels; treat that as degenerate too.
    if major * map.pps < 1.0 {
        return None;
    }
    let t0 = map.time(0.0);
    let t1 = map.time(width);
    if !(t0.is_finite() && t1.is_finite() && t1 >= t0) {
        return None;
    }
    Some(((t0 / major).floor(), major, subdivisions))
}

/// The ruler's painting, shared by `ruler_canvas` and the panel.
pub fn paint_ruler(
    bounds: Bounds<gpui::Pixels>,
    content: &RulerContent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    // Panel fill + the hairline along its bottom edge.
    window.paint_quad(gpui::fill(bounds, rgb(theme::p().panel)));
    window.paint_quad(gpui::fill(
        Bounds {
            origin: gpui::point(bounds.left(), bounds.bottom() - px(1.0)),
            size: gpui::size(bounds.size.width, px(1.0)),
        },
        theme::ink(theme::p().stroke_alpha),
    ));

    let left = f32::from(bounds.left());
    let top = f32::from(bounds.top());
    let width = f32::from(bounds.size.width);
    let Some((mut k, major, subdivisions)) = tick_plan(&content.map, width) else {
        return;
    };
    let t1 = content.map.time(width);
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
                rgb(theme::p().text_faint),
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
            rgb(theme::p().text).opacity(0.92),
        );
    }

    // The playhead's flag, stem running into the lanes' line.
    let playhead_x = left + content.map.x(content.playhead);
    crate::timeline::playhead::paint_flag(window, px(playhead_x), px(top), bounds.bottom());
    // The skimmer: its own line and head; the playhead does not move.
    if let Some(skim) = content.skim {
        let skim_x = left + content.map.x(skim);
        crate::timeline::playhead::paint_skim_line(window, px(skim_x), px(top), bounds.bottom());
        crate::timeline::playhead::paint_skim_head(window, px(skim_x), bounds.bottom());
    }
}

/// The horizontal zoom bar under the lanes (ZoomScrollBar's look): a panel
/// slot with the thumb showing what's on screen.
pub fn h_scroll_canvas(visible: f64, total: f64, scroll: f64) -> impl IntoElement {
    widgets::canvas_of(move |bounds, window, _cx| {
        window.paint_quad(gpui::fill(bounds, rgb(theme::p().panel)));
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
            rgb(theme::p().outline),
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
        window.paint_quad(gpui::fill(bounds, rgb(theme::p().panel)));
        let h = f32::from(bounds.size.height);
        let fraction = if content > 0.0 {
            (visible / content).clamp(0.05, 1.0)
        } else {
            1.0
        };
        let len = h * fraction;
        let start = if content > visible {
            ((scroll / (content - visible)) * (h - len)).clamp(0.0, h - len)
        } else {
            0.0
        };
        window.paint_quad(gpui::quad(
            Bounds {
                origin: gpui::point(bounds.left() + px(3.0), bounds.top() + px(start)),
                size: gpui::size(px(8.0), px(len)),
            },
            gpui::Corners::from(px(4.0)),
            rgb(theme::p().outline),
            gpui::Edges::default(),
            gpui::transparent_black(),
            gpui::BorderStyle::default(),
        ));
    })
    .h_full()
    .w(px(theme::RANGE_BAR_THICKNESS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_plan_rejects_degenerate_maps_instead_of_looping() {
        // pps = 0 made time(width) NaN and the loop never exited.
        assert_eq!(tick_plan(&XMap::new(0.0, 0.0), 1200.0), None);
        assert_eq!(tick_plan(&XMap::new(-10.0, 0.0), 1200.0), None);
        assert_eq!(tick_plan(&XMap::new(f64::NAN, 0.0), 1200.0), None);
        assert_eq!(tick_plan(&XMap::new(f64::INFINITY, 0.0), 1200.0), None);
        // A zero-width canvas (or no canvas at all) has nothing to tick.
        assert_eq!(tick_plan(&XMap::new(50.0, 0.0), 0.0), None);
        assert_eq!(tick_plan(&XMap::new(50.0, 0.0), -5.0), None);
        // Absurdly zoomed out: a major tick would be under a pixel wide.
        assert_eq!(tick_plan(&XMap::new(1e-9, 0.0), 1200.0), None);
    }

    #[test]
    fn tick_plan_gives_the_first_label_and_step() {
        // 73 px/s: 1s would be 73px (< 86), so the step is 2s majors; the
        // first major is floor(0 / 2) = 0.
        let (k, major, sub) = tick_plan(&XMap::new(73.0, 0.0), 1000.0).unwrap();
        assert_eq!(k, 0.0);
        assert_eq!(major, 2.0);
        assert_eq!(sub, 4);
        // Scrolled to 7.4s the first major is floor(7.4 / 2) = 3.
        let (k, _, _) = tick_plan(&XMap::new(73.0, 7.4), 1000.0).unwrap();
        assert_eq!(k, 3.0);
        // 130 px/s: 1s majors (130 >= 86).
        let (_, major, _) = tick_plan(&XMap::new(130.0, 0.0), 1000.0).unwrap();
        assert_eq!(major, 1.0);
    }
}

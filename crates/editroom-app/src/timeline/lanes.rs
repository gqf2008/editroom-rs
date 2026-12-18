//! The lanes canvas: track lanes, clip blocks with filmstrips and mirrored
//! waveforms, the empty hint, marker lines, and the playhead stem. The
//! drawing is a port of TimelineCanvas's `draw` / `drawClip` / `drawWaveform`
//! (TimelineCanvas.swift:1425–2360) at the mock's look.

use gpui::{Bounds, Corners, Edges, Window, px};

use crate::state::UiState;
use crate::theme;
use crate::timeline::geometry::{XMap, YLayout};
use crate::view_model::{ClipKind, ClipView, TimelineView, TrackKind};
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

fn quad_bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds {
        origin: gpui::point(px(x), px(y)),
        size: gpui::size(px(w), px(h)),
    }
}

fn corners(r: f32) -> Corners<gpui::Pixels> {
    Corners::from(px(r))
}

/// Paints the whole lanes area into `bounds` (lanes-local coordinates plus
/// the canvas origin).
pub struct LanesContent {
    pub timeline: TimelineView,
    pub map: XMap,
    pub layout: YLayout,
    pub scroll_y: f32,
    pub playhead: f64,
    pub empty: bool,
}

/// Draw everything; called from a canvas element (see `lanes_canvas`).
pub fn paint_lanes(
    bounds: Bounds<gpui::Pixels>,
    content: &LanesContent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let left = f32::from(bounds.left());
    let top = f32::from(bounds.top());
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);

    // The whole area sits on the bg first (gaps and zones show through).
    window.paint_quad(gpui::fill(bounds, rgb(theme::DARK.bg)));

    let scroll_y = content.scroll_y;
    let lane_top = |track: usize| top + content.layout.track_top(track) - scroll_y;
    let row_h = content.layout.row_height;

    // Lanes: the mock puts the lighter `lane` on V2 and A2, `laneAlt` (the
    // window background) on V1 and A1 — alternate within each zone, starting
    // again at the divider.
    let video_count = content.timeline.video_count();
    for (i, track) in content.timeline.tracks.iter().enumerate() {
        let within_zone = if track.kind == TrackKind::Video {
            i
        } else {
            i - video_count
        };
        let y = lane_top(i);
        let fill = if within_zone % 2 == 0 {
            theme::DARK.lane
        } else {
            theme::DARK.lane_alt
        };
        window.paint_quad(gpui::fill(quad_bounds(left, y, width, row_h), rgb(fill)));
    }

    // The divider band, lane-coloured with its hairline, like the mock.
    let dy = top + content.layout.divider_y - scroll_y;
    window.paint_quad(gpui::fill(
        quad_bounds(left, dy, width, theme::TRACK_DIVIDER),
        rgb(theme::DARK.lane),
    ));
    window.paint_quad(gpui::fill(
        quad_bounds(left, dy + theme::TRACK_DIVIDER - 1.0, width, 1.0),
        theme::ink(theme::DARK.stroke_alpha),
    ));

    // Hairline under each lane (the 1pt gaps already read as separators; the
    // mock draws explicit borders — draw them over the gap lines).
    for i in 0..content.timeline.tracks.len() {
        let y = lane_top(i) + row_h;
        window.paint_quad(gpui::fill(
            quad_bounds(left, y, width, 1.0),
            theme::ink(theme::DARK.stroke_alpha),
        ));
    }

    // An empty timeline says how to fill it, across V1.
    if content.empty {
        let hint_y = lane_top(1) + (row_h - 14.0) / 2.0;
        widgets::paint_text(
            window,
            cx,
            "Drag media here, or double-click it in the library",
            gpui::point(px(left + (width - 280.0) / 2.0), px(hint_y)),
            11.5,
            false,
            gpui::FontWeight::NORMAL,
            rgb(theme::DARK.hint),
        );
    }

    // Marker lines: faint, down through the tracks.
    for m in &content.timeline.markers {
        let mx = left + content.map.x(m.time).round();
        if !(left - 1.0..=left + width + 1.0).contains(&mx) {
            continue;
        }
        window.paint_quad(gpui::fill(
            quad_bounds(mx, top, 1.0, height),
            rgb(m.color).opacity(0.45),
        ));
    }

    // Clips, in draw order (later tracks' clips over earlier ones is fine —
    // they don't overlap vertically).
    for clip in &content.timeline.clips {
        draw_clip(clip, bounds, content, window, cx);
    }

    // Crossfades: the hatched block over the cut (drawn after both clips,
    // like the original's transition pass).
    for clip in &content.timeline.clips {
        let Some(fade) = clip.transition_in else {
            continue;
        };
        let y = top + content.layout.track_top(clip.track) - content.scroll_y + 3.0;
        let h = content.layout.row_height - 6.0;
        let cut = left + content.map.x(clip.start);
        let x0 = left + content.map.x(clip.start - fade as f64);
        let w = cut - x0;
        if w < 2.0 || x0 > left + width || cut < left {
            continue;
        }
        let radius = 4.0_f32.min(w / 2.0);
        window.paint_quad(gpui::quad(
            quad_bounds(x0, y, w, h),
            corners(radius),
            gpui::black().opacity(0.35),
            gpui::Edges::default(),
            gpui::transparent_black(),
            gpui::BorderStyle::default(),
        ));
        // The hatch: 2pt diagonal strokes every 7pt, each clipped to the
        // block (the original clips the hatch path).
        let mut sx = x0 - h;
        while sx < x0 + w {
            // The stroke runs (sx, bottom) -> (sx + h, top); clip it to the
            // block's x range, moving the endpoints up/down accordingly.
            let (ax, ay) = (sx, y + h);
            let (bx, by) = (sx + h, y);
            let lo = ax.max(bx).min(x0).max(x0);
            let _ = lo;
            let seg_x0 = ax.max(x0);
            let seg_x1 = bx.min(x0 + w);
            if seg_x1 > seg_x0 {
                // x moves linearly from ax..bx as y goes y+h..y.
                let t0 = (seg_x0 - ax) / (bx - ax);
                let t1 = (seg_x1 - ax) / (bx - ax);
                let y0 = ay + (by - ay) * t0;
                let y1 = ay + (by - ay) * t1;
                widgets::paint_line(
                    window,
                    gpui::point(px(seg_x0), px(y0)),
                    gpui::point(px(seg_x1), px(y1)),
                    2.0,
                    gpui::white().opacity(0.35),
                );
            }
            sx += 7.0;
        }
        window.paint_quad(gpui::quad(
            quad_bounds(x0, y, w, h),
            corners(radius),
            gpui::transparent_black(),
            gpui::Edges::all(px(1.5)),
            gpui::white().opacity(0.55),
            gpui::BorderStyle::default(),
        ));
    }

    // The playhead's stem, over everything.
    let ph_x = left + content.map.x(content.playhead);
    crate::timeline::playhead::paint_line(window, px(ph_x), bounds.top(), bounds.bottom());
}

/// One clip block: fill, filmstrip or mirrored waveform, title strip, label,
/// selection edge (drawClip, TimelineCanvas.swift:1884–2085).
fn draw_clip(
    c: &ClipView,
    bounds: Bounds<gpui::Pixels>,
    content: &LanesContent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let left = f32::from(bounds.left());
    let top = f32::from(bounds.top());
    let canvas_width = f32::from(bounds.size.width);
    let row_h = content.layout.row_height;

    let y = top + content.layout.track_top(c.track) - content.scroll_y;
    if y + row_h < top || y > f32::from(bounds.bottom()) {
        return;
    }
    let x = left + content.map.x(c.start);
    let w = (c.duration * content.map.pps) as f32;
    if x + w < left || x > left + canvas_width {
        return;
    }

    // The block, inset 2pt top and bottom like the original.
    let full = (x, y, w, row_h);
    let r = (x, y + 2.0, w, row_h - 4.0);
    let radius = 7.0_f32.min(r.2 / 2.0).max(0.0);
    let fill = match c.kind {
        ClipKind::Video => theme::DARK.video,
        ClipKind::Audio => theme::DARK.audio,
        ClipKind::Text => theme::DARK.text_clip,
    };

    // The fill goes down first; pictures and waves paint over it.
    if c.kind == ClipKind::Text {
        window.paint_quad(gpui::fill(
            quad_bounds(full.0, full.1, full.2, full.3),
            rgb(fill),
        ));
    } else {
        window.paint_quad(gpui::quad(
            quad_bounds(r.0, r.1, r.2, r.3),
            corners(radius),
            rgb(fill),
            Edges::default(),
            gpui::transparent_black(),
            gpui::BorderStyle::default(),
        ));
    }

    // Filmstrip tiles first (under the strip and the border), clipped to the
    // block by only drawing tiles that intersect it.
    if c.kind == ClipKind::Video
        && let Some(tiles) = &c.film_tiles
        && !tiles.is_empty()
    {
        let tile_w = (row_h - 4.0) * 16.0 / 9.0;
        let visible_left = left.max(x);
        let visible_right = (left + canvas_width).min(x + r.2);
        let first = (((visible_left - x) / tile_w).floor() as i32).max(0);
        let mut k = first;
        loop {
            let tx = x + k as f32 * tile_w;
            if tx >= visible_right {
                break;
            }
            if tx + tile_w >= visible_left {
                // A frame at its true shape with a 1pt gap between frames;
                // consecutive tiles cycle through the source's frames.
                let tile = &tiles[k.unsigned_abs() as usize % tiles.len()];
                let _ = window.paint_image(
                    quad_bounds(tx, r.1, (tile_w - 1.0).max(1.0), r.3),
                    quad_bounds(tx, r.1, (tile_w - 1.0).max(1.0), r.3),
                    Corners::default(),
                    tile.clone(),
                    0,
                    false,
                );
            }
            k += 1;
        }
        // The shade under the label strip.
        window.paint_quad(gpui::fill(
            quad_bounds(r.0, r.1, r.2, 17.0),
            gpui::black().opacity(0.45),
        ));
    }

    // The mirrored waveform around the clip's centre line.
    if let Some(wave) = &c.waveform {
        draw_waveform(wave, r, content.map, window);
    }

    // The label: name, speed suffix, dim note — the note sits after the
    // measured width of the label, not an estimate.
    if r.2 > 26.0 && r.3 > 20.0 {
        let mut label = c.name.clone();
        if let Some(speed) = c.speed_percent {
            label.push_str(&format!(" · {speed}%"));
        }
        let label_w = text_width(window, &label, 10.5, gpui::FontWeight::SEMIBOLD);
        widgets::paint_text(
            window,
            cx,
            &label,
            gpui::point(px(r.0 + 8.0), px(r.1 + 2.5)),
            10.5,
            false,
            gpui::FontWeight::SEMIBOLD,
            gpui::white().opacity(0.95),
        );
        if let Some(note) = &c.note {
            widgets::paint_text(
                window,
                cx,
                note,
                gpui::point(px(r.0 + 8.0 + label_w + 8.0), px(r.1 + 2.5)),
                10.5,
                false,
                gpui::FontWeight::MEDIUM,
                rgb(theme::DARK.text_dim),
            );
        }
    }

    // A text clip shows its faint "Aa" glyph at the left edge
    // (mock `.textclip .glyph`).
    if c.kind == ClipKind::Text && r.2 > 26.0 {
        widgets::paint_text(
            window,
            cx,
            "Aa",
            gpui::point(px(r.0 + 8.0), px(r.1 + r.3 - 24.0)),
            18.0,
            false,
            gpui::FontWeight::SEMIBOLD,
            rgb(0x3A3A3A),
        );
    }

    // Borders: white 1.5 for the picked clip, clipStroke otherwise.
    let border = if c.selected {
        rgb(theme::DARK.text)
    } else {
        rgb(theme::DARK.clip_stroke)
    };
    let border_w = if c.selected { 1.5 } else { 1.0 };
    window.paint_quad(gpui::quad(
        quad_bounds(r.0, r.1, r.2, r.3),
        corners(radius),
        gpui::transparent_black(),
        Edges::all(px(border_w)),
        border,
        gpui::BorderStyle::default(),
    ));
}

/// The mirrored waveform: 1pt bars on a 2px grid around the centre line
/// (drawWaveform's shape, the mock's "Mirrored waveforms").
fn draw_waveform(
    wave: &crate::view_model::Waveform,
    r: (f32, f32, f32, f32),
    map: XMap,
    window: &mut Window,
) {
    let (x0, y0, w, h) = r;
    let centre = y0 + h / 2.0;
    let half = h / 2.0 - 4.0;
    let bar_color = rgb(0xC5C5C1).opacity(0.7);
    let start_x = x0.max(x0); // visible clip already handled by caller bounds
    let mut px_x = start_x.ceil();
    let end_x = x0 + w;
    while px_x < end_x {
        let t_in_clip = ((px_x - x0).max(0.0) as f64) / map.pps;
        let idx = (t_in_clip * wave.peaks_per_second) as usize;
        if let Some(peak) = wave.peaks.get(idx) {
            let bh = (peak * half).max(0.75);
            window.paint_quad(gpui::fill(
                quad_bounds(px_x, centre - bh, 1.0, bh * 2.0),
                bar_color,
            ));
        }
        px_x += 2.0;
    }
    // The faint centre line.
    window.paint_quad(gpui::fill(
        quad_bounds(x0, centre - 0.5, w, 1.0),
        rgb(0xC5C5C1).opacity(0.28),
    ));
}

/// Measured width of one line of text, so labels position their tails.
fn text_width(window: &mut Window, text: &str, size: f32, weight: gpui::FontWeight) -> f32 {
    let font = gpui::Font {
        family: theme::SANS.into(),
        weight,
        ..Default::default()
    };
    let run = gpui::TextRun {
        len: text.chars().count(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_text(text.into(), px(size), &[run], None, None)
        .ok()
        .and_then(|lines| lines.first().map(|line| f32::from(line.width())))
        .unwrap_or(text.chars().count() as f32 * size * 0.55)
}

/// Builds the lanes content from a snapshot and the UI state for a lane width.
pub fn lanes_content(
    timeline: &TimelineView,
    state: &UiState,
    lane_width: f32,
    playhead: f64,
) -> LanesContent {
    let pps = state.pps(lane_width);
    let audio = timeline
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .count();
    let video = timeline.tracks.len() - audio;
    LanesContent {
        timeline: TimelineView {
            tracks: timeline.tracks.clone(),
            clips: timeline.clips.clone(),
            markers: timeline.markers.clone(),
            duration: timeline.duration,
        },
        map: XMap::new(pps, state.scroll_x_seconds),
        layout: YLayout::new(video, audio, theme::TRACK_ROW_HEIGHT),
        scroll_y: state.scroll_y,
        playhead,
        empty: timeline.clips.is_empty(),
    }
}

/// Unused warning guard: TrackView is referenced for the video/audio split.
#[allow(dead_code)]
fn _uses(track: &TrackKind) -> TrackKind {
    *track
}

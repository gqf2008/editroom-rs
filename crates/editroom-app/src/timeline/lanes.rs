//! The lanes canvas: track lanes, clip blocks with filmstrips and mirrored
//! waveforms, the empty hint, marker lines, and the playhead stem. The
//! drawing is a port of TimelineCanvas's `draw` / `drawClip` / `drawWaveform`
//! (TimelineCanvas.swift:1425–2360) at the mock's look.

use gpui::{Bounds, Corners, Edges, SharedString, Window, px};

use crate::i18n::{self, Key};
use crate::state::UiState;
use crate::theme;
use crate::timeline::geometry::{XMap, YLayout};
use crate::view_model::{
    CaptionBlockView, CaptionStatusView, CaptionsView, ClipKind, ClipView, TimelineView, TrackKind,
};
use crate::widgets;

use editroom_editor::interaction::RULER_HEIGHT as INTERACTION_RULER_HEIGHT;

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
    /// The toolbar's Strip toggle: when off, video clips draw without their
    /// filmstrip frames (the "Filmstrips" command flips this).
    pub show_filmstrips: bool,
    /// A trim drag's previewed edge time (drawn as a snap-coloured line).
    pub trim_preview: Option<f64>,
    /// The move drag's ghost: clips (view ids) at `start + delta`.
    pub move_preview: Option<crate::state::MovePreview>,
    /// The clip gain-line drag's preview (its line is drawn brighter).
    pub gain_preview: Option<crate::state::GainPreview>,
    /// The audio clip (view id) whose gain line the pointer is over while
    /// idle: its line is drawn brighter and 2pt, like the drag preview.
    pub hover_gain: Option<u64>,
    /// The ripple trim preview span (accent band).
    pub ripple_preview: Option<(f64, f64)>,
    /// The skimmer time while skimming (`None` when not skimming).
    pub skim: Option<f64>,
    /// The value bubble a fade or gain drag shows (original `bubble`).
    pub bubble: Option<DragBubble>,
    /// The caption track's row (only when the project has a caption track).
    pub captions: Option<CaptionsLanes>,
}

/// What the caption track draws: its blocks, the hidden flag and the
/// structured transcription status (for the empty note).
#[derive(Clone)]
pub struct CaptionsLanes {
    pub hidden: bool,
    pub blocks: Vec<CaptionBlockView>,
    pub status: CaptionStatusView,
    /// Selected block ids (`UiState::caption_selection`).
    pub selected: Vec<String>,
}

/// The value bubble a fade or gain drag shows (original `TimelineCanvas`
/// `bubble`, `TimelineCanvas.swift:677-690, 1626-1637`): the text, how far
/// the bubble's anchor sits right of the pointer (fade: centred on the
/// pointer; gain: `p.x + 12`) and the pointer anchor in timeline-view
/// coordinates (`(time, view y)` — the same shape as `UiState::pointer`).
#[derive(Clone, Debug, PartialEq)]
pub struct DragBubble {
    pub text: String,
    pub offset_x: f32,
    pub anchor: (f64, f64),
}

/// The drag value bubble for the current UI state: a fade drag shows the
/// dragged fade's length as `"%.2fs"`; a gain-line drag shows the clip's
/// level through `formatDB` (`"−16.0 dB"`, `"+3.0 dB"`, `"−∞ dB"`). The
/// bubble appears only once the drag has actually moved (original
/// `TimelineCanvas` sets `bubble` in `mouseDragged`, never on mouse-down).
pub fn drag_bubble(state: &UiState) -> Option<DragBubble> {
    let anchor = state.pointer?;
    if !state.drag_bubble_moved {
        return None;
    }
    if let Some(preview) = &state.fade_preview {
        let fade_in = state.fade_drag_in?;
        let value = if fade_in {
            preview.fade_in
        } else {
            preview.fade_out
        };
        return Some(DragBubble {
            text: format!("{value:.2}s"),
            offset_x: 0.0,
            anchor,
        });
    }
    let preview = state.gain_preview.as_ref()?;
    Some(DragBubble {
        text: format_gain_db_bubble(preview.gain_db),
        offset_x: 12.0,
        anchor,
    })
}

/// `formatDB` (Project.swift:1410-1414): "−∞ dB" at or below −59.5 dB,
/// otherwise one decimal rounded with an explicit sign and a real minus.
pub(crate) fn format_gain_db_bubble(db: f64) -> String {
    if db <= -59.5 {
        return "−∞ dB".to_string();
    }
    let v = (db * 10.0).round() / 10.0;
    let sign = if v > 0.0 {
        "+"
    } else if v < 0.0 {
        "−"
    } else {
        ""
    };
    format!("{sign}{:.1} dB", v.abs())
}

/// The bubble's rect in lanes-canvas space: the anchor is the pointer
/// (`anchor_x + offset_x`, `anchor_y - 22`); the text is centred in a box
/// 14 pt wider and 6 pt taller than it, clamped 4 pt inside the left/right
/// edges and 2 pt below the top (original `TimelineCanvas.swift:1626-1637`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn bubble_rect(
    anchor_x: f32,
    anchor_y: f32,
    offset_x: f32,
    text_w: f32,
    text_h: f32,
    left: f32,
    top: f32,
    width: f32,
) -> (f32, f32, f32, f32) {
    let w = text_w + 14.0;
    let h = text_h + 6.0;
    let ax = anchor_x + offset_x;
    let ay = anchor_y - 22.0;
    let min_x = left + 4.0;
    let max_x = (left + width - w - 4.0).max(min_x);
    let x = (ax - text_w / 2.0 - 7.0).clamp(min_x, max_x);
    let y = (ay - text_h / 2.0 - 3.0).max(top + 2.0);
    (x, y, w, h)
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
    window.paint_quad(gpui::fill(bounds, rgb(theme::p().bg)));

    let scroll_y = content.scroll_y;
    let lane_top = |track: usize| top + content.layout.track_top(track) - scroll_y;
    let row_h = content.layout.row_height;

    // Lanes sit on the window background; the bands separate by hairlines.
    for i in 0..content.timeline.tracks.len() {
        let y = lane_top(i);
        window.paint_quad(gpui::fill(
            quad_bounds(left, y, width, row_h),
            rgb(theme::p().bg),
        ));
    }

    // The divider band, lane-coloured with its hairline, like the mock.
    let dy = top + content.layout.divider_y - scroll_y;
    window.paint_quad(gpui::fill(
        quad_bounds(left, dy, width, theme::TRACK_DIVIDER),
        rgb(theme::p().lane),
    ));
    window.paint_quad(gpui::fill(
        quad_bounds(left, dy + theme::TRACK_DIVIDER - 1.0, width, 1.0),
        theme::ink(theme::p().stroke_alpha),
    ));

    // Hairline under each lane (the 1pt gaps already read as separators; the
    // mock draws explicit borders — draw them over the gap lines).
    for i in 0..content.timeline.tracks.len() {
        let y = lane_top(i) + row_h;
        window.paint_quad(gpui::fill(
            quad_bounds(left, y, width, 1.0),
            theme::ink(theme::p().stroke_alpha),
        ));
    }

    // The caption track: its lane and blocks of words (`TimelineCanvas.draw`
    // / `drawCaptions`, TimelineCanvas.swift:1445–1451, 1669–1704).
    if let (Some(cap), Some(cy)) = (&content.captions, content.layout.caption_y) {
        let lane_y = top + cy - scroll_y;
        let lane_h = editroom_editor::interaction::CAPTION_ROW_HEIGHT as f32;
        if lane_y + lane_h > top && lane_y < top + height {
            // Hidden: the lane and blocks dim like the original's 40% blend.
            let dim = if cap.hidden { 0.4 } else { 1.0 };
            window.paint_quad(gpui::fill(
                quad_bounds(left, lane_y, width, lane_h),
                rgb(theme::p().lane).opacity(dim),
            ));
            window.paint_quad(gpui::fill(
                quad_bounds(left, lane_y + lane_h, width, 1.0),
                theme::ink(theme::p().stroke_alpha),
            ));
            if cap.blocks.is_empty() {
                let note: Option<String> = match &cap.status {
                    CaptionStatusView::Listening { .. } => {
                        Some(i18n::t(Key::TimelineCaptionListening).to_string())
                    }
                    CaptionStatusView::NoSpeech | CaptionStatusView::Ready => {
                        Some(i18n::t(Key::CaptionStatusNoSpeech).to_string())
                    }
                    CaptionStatusView::Unavailable { reason } => {
                        Some(crate::tf!(i18n::t(Key::CaptionStatusUnavailable), reason))
                    }
                    CaptionStatusView::Error { reason } => {
                        Some(crate::tf!(i18n::t(Key::CaptionStatusError), reason))
                    }
                    CaptionStatusView::Off => None,
                };
                if let Some(note) = note {
                    let note_h = 11.5 * 1.2;
                    widgets::paint_text(
                        window,
                        cx,
                        &note,
                        gpui::point(px(left + 12.0), px(lane_y + (lane_h - note_h) / 2.0)),
                        11.5,
                        false,
                        gpui::FontWeight::NORMAL,
                        rgb(theme::p().hint),
                    );
                }
            } else {
                let alpha = if cap.hidden { 0.45 } else { 1.0 };
                for b in &cap.blocks {
                    let full_x = left + content.map.x(b.start);
                    let full_w = (((b.end - b.start) * content.map.pps) as f32).max(2.0);
                    if full_x + full_w < left - 4.0 || full_x > left + width + 4.0 {
                        continue;
                    }
                    // insetBy(dx: min(0.5, w/4), dy: 3): the block's rounded
                    // body inside the caption row.
                    let dx = 0.5_f32.min(full_w / 4.0);
                    let r = (
                        full_x + dx,
                        lane_y + 3.0,
                        (full_w - 2.0 * dx).max(0.0),
                        (lane_h - 6.0).max(0.0),
                    );
                    let radius = 5.0_f32.min(r.2 / 2.0).max(0.0);
                    window.paint_quad(gpui::quad(
                        quad_bounds(r.0, r.1, r.2, r.3),
                        corners(radius),
                        rgb(theme::p().text_clip).opacity(alpha),
                        gpui::Edges::default(),
                        gpui::transparent_black(),
                        gpui::BorderStyle::default(),
                    ));
                    // The words, from the visible left edge + 6pt, cut to
                    // fit the block (the original clips the text to the
                    // block's rounded rect; the canvas has no text clip, so
                    // an overlong label is truncated with an ellipsis).
                    if r.2 > 18.0 {
                        let text_x = r.0.max(left) + 6.0;
                        let max_w = (r.0 + r.2 - text_x - 2.0).max(0.0);
                        if max_w > 0.0 {
                            let label = fit_caption_label(
                                window,
                                &b.text,
                                max_w,
                                10.5,
                                gpui::FontWeight::MEDIUM,
                            );
                            let text_h = 10.5 * 1.2;
                            widgets::paint_text(
                                window,
                                cx,
                                &label,
                                gpui::point(px(text_x), px(r.1 + (r.3 - text_h) / 2.0)),
                                10.5,
                                false,
                                gpui::FontWeight::MEDIUM,
                                gpui::white().opacity(0.92 * alpha),
                            );
                        }
                    }
                    if cap.selected.iter().any(|id| id == &b.id) {
                        window.paint_quad(gpui::quad(
                            quad_bounds(r.0, r.1, r.2, r.3),
                            corners(radius),
                            gpui::transparent_black(),
                            gpui::Edges::all(px(1.5)),
                            rgb(theme::p().text),
                            gpui::BorderStyle::default(),
                        ));
                    }
                }
            }
        }
    }

    // An empty timeline says how to fill it, across V1.
    if content.empty {
        let hint_y = lane_top(1) + (row_h - 14.0) / 2.0;
        widgets::paint_text(
            window,
            cx,
            i18n::t(Key::TimelineEmptyHint),
            gpui::point(px(left + (width - 280.0) / 2.0), px(hint_y)),
            11.5,
            false,
            gpui::FontWeight::NORMAL,
            rgb(theme::p().hint),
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

    // The trim drag's preview edge: a vertical snap-coloured line.
    if let Some(t) = content.trim_preview {
        let x = left + content.map.x(t).round();
        if (left - 2.0..=left + width + 2.0).contains(&x) {
            window.paint_quad(gpui::fill(
                quad_bounds(x - 1.0, top, 2.0, height),
                rgb(theme::SNAP),
            ));
        }
    }

    // The ripple trim preview: the stretch Q/W would remove.
    if let Some((a, b)) = content.ripple_preview {
        let x0 = left + content.map.x(a);
        let x1 = left + content.map.x(b);
        if x1 > x0 {
            window.paint_quad(gpui::fill(
                quad_bounds(x0, top, x1 - x0, height),
                rgb(theme::SNAP).opacity(0.18),
            ));
            for x in [x0, x1] {
                window.paint_quad(gpui::fill(
                    quad_bounds(x - 1.0, top, 2.0, height),
                    rgb(theme::SNAP).opacity(0.9),
                ));
            }
        }
    }

    // Clips, in draw order (later tracks' clips over earlier ones is fine —
    // they don't overlap vertically).
    for clip in &content.timeline.clips {
        draw_clip(clip, bounds, content, window, cx);
    }

    // The move drag's ghost: each moved clip's outline at its new spot, plus
    // the snap guide line when the move snapped to a neighbour edge/marker.
    if let Some(preview) = &content.move_preview {
        for clip in &content.timeline.clips {
            if !preview.clips.contains(&clip.id) {
                continue;
            }
            let y = top + content.layout.track_top(clip.track) - content.scroll_y + 3.0;
            let h = content.layout.row_height - 6.0;
            let x = left + content.map.x(clip.start + preview.delta);
            let w = (clip.duration * content.map.pps) as f32;
            if w <= 0.0 || x > left + width || x + w < left {
                continue;
            }
            window.paint_quad(gpui::quad(
                quad_bounds(x, y, w, h),
                corners(5.0),
                rgb(theme::p().accent).opacity(0.25),
                gpui::Edges::all(px(1.5)),
                rgb(theme::p().accent),
                gpui::BorderStyle::default(),
            ));
        }
        if let Some(snap) = preview.snap_to {
            let sx = left + content.map.x(snap).round();
            if (left - 2.0..=left + width + 2.0).contains(&sx) {
                window.paint_quad(gpui::fill(
                    quad_bounds(sx - 1.0, top, 2.0, height),
                    rgb(theme::SNAP).opacity(0.9),
                ));
            }
        }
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
        let kind = clip.transition_kind.unwrap_or("dissolve");
        window.paint_quad(gpui::quad(
            quad_bounds(x0, y, w, h),
            corners(radius),
            gpui::black().opacity(match kind {
                "dipToBlack" => 0.62,
                "wipe" => 0.25,
                _ => 0.35,
            }),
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
        // Kind badge: Dissolve / Dip / Wipe (short, clipped inside the block).
        let badge = match kind {
            "dipToBlack" => "DIP",
            "wipe" => "WIPE",
            _ => "DISS",
        };
        if w >= 30.0 {
            widgets::paint_text(
                window,
                cx,
                badge,
                gpui::point(px(x0 + 4.0), px(y + h - 13.0)),
                8.5,
                false,
                gpui::FontWeight::SEMIBOLD,
                gpui::white().opacity(0.85),
            );
        }
    }

    // The playhead's stem, over everything; the skimmer's line under it.
    if let Some(skim) = content.skim {
        let skim_x = left + content.map.x(skim);
        crate::timeline::playhead::paint_skim_line(
            window,
            px(skim_x),
            bounds.top(),
            bounds.bottom(),
        );
    }
    let ph_x = left + content.map.x(content.playhead);
    crate::timeline::playhead::paint_line(window, px(ph_x), bounds.top(), bounds.bottom());

    // The fade/gain drag's value bubble, over everything (original `draw`'s
    // `bubble` block): a dark rounded box with mono semibold white text;
    // the canvas draws it so it never blocks the drag or hit tests.
    if let Some(bubble) = &content.bubble {
        let anchor_x = left + content.map.x(bubble.anchor.0);
        let anchor_y = top + (bubble.anchor.1 - INTERACTION_RULER_HEIGHT) as f32;
        let text_size = 10.5_f32;
        let text_h = text_size * 1.2;
        let text_w = text_width(
            window,
            &bubble.text,
            text_size,
            gpui::FontWeight::SEMIBOLD,
            true,
        );
        let (bx, by, bw, bh) = bubble_rect(
            anchor_x,
            anchor_y,
            bubble.offset_x,
            text_w,
            text_h,
            left,
            top,
            width,
        );
        window.paint_quad(gpui::quad(
            quad_bounds(bx, by, bw, bh),
            corners(5.0),
            gpui::hsla(0.0, 0.0, 0.05, 0.92),
            gpui::Edges::default(),
            gpui::transparent_black(),
            gpui::BorderStyle::default(),
        ));
        widgets::paint_text(
            window,
            cx,
            &bubble.text,
            gpui::point(px(bx + 7.0), px(by + 3.0)),
            text_size,
            true,
            gpui::FontWeight::SEMIBOLD,
            gpui::white(),
        );
    }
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

    // The block, inset 3pt top and bottom like the original.
    let r = (x, y + 3.0, w, row_h - 6.0);
    let radius = 6.0_f32.min(r.2 / 2.0).max(0.0);
    let fill = match c.kind {
        ClipKind::Video => theme::p().video,
        ClipKind::Audio => theme::p().audio,
        ClipKind::Text => theme::p().text_clip,
    };

    // The fill goes down first; pictures and waves paint over it. An offline
    // clip is the hatched dark block (the screenshot's dance-club).
    window.paint_quad(gpui::quad(
        quad_bounds(r.0, r.1, r.2, r.3),
        corners(radius),
        rgb(fill),
        Edges::default(),
        gpui::transparent_black(),
        gpui::BorderStyle::default(),
    ));

    // Filmstrip tiles (under the label), clipped to the block by only
    // drawing tiles that intersect it.
    if c.kind == ClipKind::Video
        && content.show_filmstrips
        && !c.offline
        && let Some(tiles) = &c.film_tiles
        && !tiles.is_empty()
    {
        let tile_w = c.tile_w.max(12.0);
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
    }

    // An offline clip gets the white diagonal hatch over its fill.
    if c.offline {
        hatch_block(r, radius, window);
    }

    // The waveform: a filled silhouette around the clip's centre line, its
    // amplitude scaled by the clip's gain. Only the part inside the canvas
    // is drawn (at high zoom a clip can be tens of thousands of points wide).
    if let Some(wave) = &c.waveform {
        let vis_left = left.max(r.0);
        let vis_right = (left + canvas_width).min(r.0 + r.2);
        draw_waveform(wave, r, content.map, c.gain_db, vis_left, vis_right, window);
    }

    // The label: name, speed suffix, grade dot, gain — drawn twice (a dark
    // copy under the white one stands in for the original's text shadow).
    if r.2 > 26.0 && r.3 > 20.0 {
        let mut label = if c.kind == ClipKind::Text {
            match &c.text_string {
                Some(text) => format!("Aa {text}"),
                None => c.name.clone(),
            }
        } else {
            c.name.clone()
        };
        if let Some(speed) = c.speed_percent {
            label.push_str(&format!(" · {speed}%"));
        }
        if c.freeze {
            label.push_str(i18n::t(Key::TimelineBadgeFreeze));
        }
        if c.reversed {
            label.push_str(i18n::t(Key::TimelineBadgeRev));
        }
        if c.ramp {
            label.push_str(i18n::t(Key::TimelineBadgeRamp));
        }
        let label_w = text_width(window, &label, 10.5, gpui::FontWeight::SEMIBOLD, false);
        let label_origin = gpui::point(px(r.0 + 8.0), px(r.1 + 2.5));
        widgets::paint_text(
            window,
            cx,
            &label,
            gpui::point(label_origin.x + px(0.0), label_origin.y + px(0.8)),
            10.5,
            false,
            gpui::FontWeight::SEMIBOLD,
            gpui::black().opacity(0.65),
        );
        widgets::paint_text(
            window,
            cx,
            &label,
            label_origin,
            10.5,
            false,
            gpui::FontWeight::SEMIBOLD,
            gpui::white().opacity(0.95),
        );
        // The grade wheel dot after the name ("● Graded").
        if c.graded {
            draw_grade_dot(window, r.0 + 8.0 + label_w + 9.0, r.1 + 9.0);
        }
        // Audio clips carry their gain after the name, dimmer.
        if c.kind == ClipKind::Audio && (c.gain_db.abs() > 0.05 || true) {
            let gain = format_gain_db(c.gain_db);
            let gain_x = r.0 + 8.0 + label_w + if c.graded { 18.0 } else { 8.0 };
            widgets::paint_text(
                window,
                cx,
                &gain,
                gpui::point(px(gain_x), px(r.1 + 2.5)),
                10.5,
                false,
                gpui::FontWeight::MEDIUM,
                rgb(theme::p().text_dim),
            );
        }
    }

    // Fade handles: the diagonal from the corner to the dot at the fade's end.
    draw_fades(c, r, content.map, window);

    // The level line of an audio clip (TimelineCanvas.swift:2019–2026):
    // `gain_norm(db)` of the row height from its top; brighter and 2pt while
    // its drag is previewing.
    if c.kind == ClipKind::Audio && w > 8.0 {
        let gy = (y + editroom_editor::interaction::gain_norm(c.gain_db as f64) as f32 * row_h)
            .round()
            + 0.5;
        let hot = content.hover_gain == Some(c.id)
            || content
                .gain_preview
                .as_ref()
                .is_some_and(|preview| preview.clip == c.id);
        widgets::paint_line(
            window,
            gpui::point(px(x), px(gy)),
            gpui::point(px(x + w), px(gy)),
            if hot { 2.0 } else { 1.0 },
            gpui::white().opacity(if hot { 1.0 } else { 0.5 }),
        );
    }

    // Borders: white 1.5 for the picked clip, clipStroke otherwise.
    let border = if c.selected {
        rgb(theme::p().text)
    } else if c.linked_selected {
        rgb(theme::p().accent)
    } else {
        rgb(theme::p().clip_stroke)
    };
    let border_w = if c.selected || c.linked_selected {
        1.5
    } else {
        1.0
    };
    window.paint_quad(gpui::quad(
        quad_bounds(r.0, r.1, r.2, r.3),
        corners(radius),
        gpui::transparent_black(),
        Edges::all(px(border_w)),
        border,
        gpui::BorderStyle::default(),
    ));
}

/// The white diagonal hatch that marks an offline clip.
fn hatch_block(r: (f32, f32, f32, f32), radius: f32, window: &mut Window) {
    let (x0, y0, w, h) = r;
    let mut sx = x0 - h;
    while sx < x0 + w {
        let seg_x0 = sx.max(x0);
        let seg_x1 = (sx + h).min(x0 + w);
        if seg_x1 > seg_x0 && (sx + h) > x0 {
            let bx = sx + h;
            let by = y0;
            let t0 = (seg_x0 - sx) / (bx - sx);
            let t1 = (seg_x1 - sx) / (bx - sx);
            let ya = y0 + h;
            let y0l = ya + (by - ya) * t0;
            let y1 = ya + (by - ya) * t1;
            widgets::paint_line(
                window,
                gpui::point(px(seg_x0), px(y0l)),
                gpui::point(px(seg_x1), px(y1)),
                2.0,
                gpui::white().opacity(0.30),
            );
        }
        sx += 7.0;
    }
    let _ = radius;
}

/// The small grade wheel after a graded clip's name.
fn draw_grade_dot(window: &mut Window, cx: f32, cy: f32) {
    let steps = 12;
    let outer = 4.5;
    let inner = 2.8;
    for i in 0..steps {
        let a0 = (i as f32 / steps as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / steps as f32) * std::f32::consts::TAU;
        let hue = gpui::hsla(a0 / std::f32::consts::TAU, 0.7, 0.6, 1.0);
        let mut b = gpui::PathBuilder::fill();
        b.move_to(gpui::point(
            px(cx + inner * a0.cos()),
            px(cy + inner * a0.sin()),
        ));
        b.line_to(gpui::point(
            px(cx + outer * a0.cos()),
            px(cy + outer * a0.sin()),
        ));
        b.line_to(gpui::point(
            px(cx + outer * a1.cos()),
            px(cy + outer * a1.sin()),
        ));
        b.line_to(gpui::point(
            px(cx + inner * a1.cos()),
            px(cy + inner * a1.sin()),
        ));
        b.close();
        if let Ok(path) = b.build() {
            window.paint_path(path, hue);
        }
    }
}

/// "−16.0 dB" with a real minus, like the screenshot's audio labels.
fn format_gain_db(db: f32) -> String {
    let s = format!("{db:.1}");
    if db < 0.0 {
        format!("−{} dB", s.trim_start_matches('-'))
    } else if db.abs() < 0.05 {
        "0.0 dB".to_string()
    } else {
        format!("{s} dB")
    }
}

/// Fade handles: the curve from the clip corner to the round white dot at the
/// fade's end, shaped by the clip's fade curve (linear / exponential /
/// logarithmic / S-curve).
fn draw_fades(c: &ClipView, r: (f32, f32, f32, f32), map: XMap, window: &mut Window) {
    let (x0, y0, w, h) = r;
    for (fade, is_in, curve) in [
        (c.fade_in, true, c.fade_in_curve),
        (c.fade_out, false, c.fade_out_curve),
    ] {
        if fade <= 0.01 {
            continue;
        }
        let fw = (fade as f64 * map.pps) as f32;
        let handle_y = y0 + 6.0;
        let (hx, dir) = if is_in {
            ((x0 + fw).min(x0 + w - 6.0), 1.0_f32)
        } else {
            ((x0 + w - fw).max(x0 + 6.0), -1.0_f32)
        };
        // Sample the curve: t goes 0..1 along the fade (inward), gain = curve(t).
        let steps = 8;
        let mut prev: Option<(f32, f32)> = None;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let gain = curve_gain(curve, t);
            let x = if is_in {
                x0 + t * (hx - x0)
            } else {
                (x0 + w) + t * (hx - (x0 + w))
            };
            let base_y = y0 + h - 2.0;
            let y = base_y - gain * (base_y - handle_y);
            if let Some((px0, py0)) = prev {
                widgets::paint_line(
                    window,
                    gpui::point(px(px0), px(py0)),
                    gpui::point(px(x), px(y)),
                    1.0,
                    gpui::white().opacity(0.75),
                );
            }
            prev = Some((x, y));
        }
        let _ = dir;
        // The round handle at the line's top end.
        let mut b = gpui::PathBuilder::fill();
        b.move_to(gpui::point(px(hx + 3.5), px(handle_y)));
        b.arc_to(
            gpui::point(px(3.5), px(3.5)),
            px(0.0),
            false,
            false,
            gpui::point(px(hx - 3.5), px(handle_y)),
        );
        b.arc_to(
            gpui::point(px(3.5), px(3.5)),
            px(0.0),
            false,
            false,
            gpui::point(px(hx + 3.5), px(handle_y)),
        );
        b.close();
        if let Ok(path) = b.build() {
            window.paint_path(path, gpui::white());
        }
    }
}

/// A fade curve's gain at progress `t` (0 silent, 1 full) — the same shapes
/// as `editroom_project::FadeCurve::apply`.
fn curve_gain(key: &str, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match key {
        "easeIn" => t * t * t,
        "easeOut" => 1.0 - (1.0 - t).powi(3),
        "smooth" => t * t * (3.0 - 2.0 * t),
        _ => t,
    }
}

/// The x-range the waveform bars actually span: the clip's own x-range
/// intersected with the canvas's visible x-range.
pub(crate) fn visible_bar_range(
    clip_start: f32,
    clip_end: f32,
    visible_left: f32,
    visible_right: f32,
) -> (f32, f32) {
    let start = clip_start.max(visible_left).min(clip_end);
    let end = clip_end.min(visible_right).max(start);
    (start, end)
}

/// The waveform: a filled silhouette around the clip's centre line, drawn as
/// adjacent 2pt bars so the shape reads solid like the real app's, its
/// amplitude scaled by the clip's gain (`dbToLinear`).
#[allow(clippy::too_many_arguments)]
fn draw_waveform(
    wave: &crate::view_model::Waveform,
    r: (f32, f32, f32, f32),
    map: XMap,
    gain_db: f32,
    visible_left: f32,
    visible_right: f32,
    window: &mut Window,
) {
    let (x0, y0, w, h) = r;
    let centre = y0 + h / 2.0;
    let half = h / 2.0 - 3.0;
    // RMS sits well under the peaks, so lift the window's own maximum to
    // fill the lane (drawWaveform's `lift`, normalised per clip window).
    let window_max = wave.peaks.iter().cloned().fold(0.0_f32, f32::max).max(0.02);
    let gain = 10.0_f32.powf(gain_db / 20.0);
    let bar_color = rgb(theme::p().meter_low).opacity(0.75);
    // Skip bars outside the canvas: a zoomed-in clip is far wider than the
    // window and used to paint all ~22k of its bars every frame.
    let (start_x, end_x) = visible_bar_range(x0, x0 + w, visible_left, visible_right);
    if end_x <= start_x {
        return;
    }
    let mut px_x = start_x.ceil();
    let mut prev: Option<f32> = None;
    while px_x < end_x {
        let t_in_clip = ((px_x - x0).max(0.0) as f64) / map.pps;
        let idx = (t_in_clip * wave.peaks_per_second) as usize;
        // Light smoothing over three samples keeps the edge soft.
        let peak = [
            wave.peaks.get(idx.saturating_sub(1)),
            wave.peaks.get(idx),
            wave.peaks.get(idx + 1),
        ]
        .iter()
        .filter_map(|v| v.copied())
        .sum::<f32>()
            / 3.0;
        let bh = ((peak / window_max * gain).clamp(0.0, 1.0) * half).max(0.5);
        if let Some(p) = prev {
            // Fill the gap between neighbours so the silhouette is solid.
            let top = centre - bh.max(p);
            let bottom = centre + bh.max(p);
            window.paint_quad(gpui::fill(
                quad_bounds(px_x - 1.0, top, 2.0, bottom - top),
                bar_color,
            ));
        } else {
            window.paint_quad(gpui::fill(
                quad_bounds(px_x, centre - bh, 2.0, bh * 2.0),
                bar_color,
            ));
        }
        prev = Some(bh);
        px_x += 2.0;
    }
}

/// Measured width of one line of text, so labels position their tails and
/// the drag bubble sizes itself; `mono` shapes in the monospaced family.
fn text_width(
    window: &mut Window,
    text: &str,
    size: f32,
    weight: gpui::FontWeight,
    mono: bool,
) -> f32 {
    let font = gpui::Font {
        family: SharedString::from(if mono { theme::MONO } else { theme::SANS }),
        fallbacks: widgets::mono_fallbacks(mono),
        weight,
        ..Default::default()
    };
    let run = gpui::TextRun {
        len: widgets::text_run_len(text),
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

/// Truncates one caption block's label to the block's width: whole UTF-8
/// characters up to `max_w`, ending in an ellipsis when cut (the original
/// clips the text to the block's rounded rect; GPUI cannot clip text to an
/// arbitrary path without a mask, so the label is cut instead).
fn fit_caption_label(
    window: &mut Window,
    text: &str,
    max_w: f32,
    size: f32,
    weight: gpui::FontWeight,
) -> String {
    truncate_label(text, max_w, |probe| {
        text_width(window, probe, size, weight, false)
    })
}

/// The pure truncation behind [`fit_caption_label`]: whole characters up to
/// `max_w` with a trailing `…` when cut, guaranteed never to measure wider
/// than `max_w` (so the label stays inside the block). Falls back to the
/// ellipsis alone, or nothing, when even that does not fit.
fn truncate_label(text: &str, max_w: f32, mut width_of: impl FnMut(&str) -> f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if width_of(text) <= max_w {
        return text.to_string();
    }
    let ellipsis = "…";
    let mut shown = String::new();
    for ch in text.chars() {
        let mut probe = shown.clone();
        probe.push(ch);
        probe.push_str(ellipsis);
        if width_of(&probe) > max_w {
            break;
        }
        shown.push(ch);
    }
    if shown.is_empty() {
        // Not even one character fits: show the ellipsis alone when it does.
        if width_of(ellipsis) <= max_w {
            return ellipsis.to_string();
        }
        return String::new();
    }
    shown.push_str(ellipsis);
    shown
}

/// Builds the lanes content from a snapshot and the UI state for a lane width.
pub fn lanes_content(
    timeline: &TimelineView,
    captions: &CaptionsView,
    state: &UiState,
    lane_width: f32,
    playhead: f64,
) -> LanesContent {
    let pps = state.pps(lane_width, timeline.duration);
    let audio = timeline
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .count();
    let video = timeline.tracks.len() - audio;
    // A fade or gain drag previews through the clip's own drawn values until
    // the editor commits on mouse-up.
    let mut clips = timeline.clips.clone();
    if let Some(preview) = &state.fade_preview
        && let Some(clip) = clips.iter_mut().find(|clip| clip.id == preview.clip)
    {
        clip.fade_in = preview.fade_in as f32;
        clip.fade_out = preview.fade_out as f32;
    }
    if let Some(preview) = &state.gain_preview
        && let Some(clip) = clips.iter_mut().find(|clip| clip.id == preview.clip)
    {
        clip.gain_db = preview.gain_db as f32;
    }
    LanesContent {
        timeline: TimelineView {
            tracks: timeline.tracks.clone(),
            clips,
            markers: timeline.markers.clone(),
            duration: timeline.duration,
        },
        map: XMap::new(pps, state.scroll_x_seconds),
        layout: YLayout::with_captions(video, audio, theme::TRACK_ROW_HEIGHT, captions.present),
        scroll_y: state.scroll_y,
        playhead,
        empty: timeline.clips.is_empty(),
        show_filmstrips: state.filmstrips,
        trim_preview: state.trim_preview,
        move_preview: state.move_preview.clone(),
        gain_preview: state.gain_preview.clone(),
        hover_gain: state.hover_gain,
        ripple_preview: state.ripple_preview,
        skim: state.skim_time,
        bubble: drag_bubble(state),
        captions: captions.present.then(|| CaptionsLanes {
            hidden: captions.hidden,
            blocks: captions.blocks.clone(),
            status: captions.status.clone(),
            selected: state.caption_selection.clone(),
        }),
    }
}

/// Unused warning guard: TrackView is referenced for the video/audio split.
#[allow(dead_code)]
fn _uses(track: &TrackKind) -> TrackKind {
    *track
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_bars_are_clipped_to_the_visible_canvas() {
        // A clip 5000 pt wide seen through a 150 pt window: only the bars in
        // the window are drawn (~75 bars instead of 2500).
        let (start, end) = visible_bar_range(0.0, 5000.0, 1000.0, 1150.0);
        assert_eq!((start, end), (1000.0, 1150.0));
        assert_eq!(((end - start) / 2.0).ceil() as usize, 75);
        // A clip that starts inside the window keeps its own start.
        let (start, end) = visible_bar_range(1200.0, 5000.0, 1000.0, 1150.0);
        assert_eq!((start, end), (1200.0, 1200.0));
        // Fully visible: the whole clip.
        let (start, end) = visible_bar_range(100.0, 220.0, 0.0, 1000.0);
        assert_eq!((start, end), (100.0, 220.0));
        // Entirely off-screen to the right: empty range.
        let (start, end) = visible_bar_range(2000.0, 2500.0, 0.0, 1000.0);
        assert_eq!((start, end), (2000.0, 2000.0));
    }

    #[test]
    fn drag_bubbles_show_fade_seconds_and_gain_db_and_clamp_to_the_canvas() {
        // Fade drags show the dragged fade's length as "%.2fs", centred on
        // the pointer; gain drags show formatDB at p.x + 12.
        let mut state = UiState::new();
        assert_eq!(drag_bubble(&state), None, "no pointer, no bubble");
        state.pointer = Some((1.5, 40.0));
        assert_eq!(drag_bubble(&state), None, "no preview, no bubble");
        state.fade_preview = Some(crate::state::FadePreview {
            clip: 7,
            fade_in: 1.25,
            fade_out: 2.5,
        });
        state.fade_drag_in = Some(true);
        assert_eq!(
            drag_bubble(&state),
            None,
            "a press without movement shows no bubble"
        );
        state.drag_bubble_moved = true;
        let bubble = drag_bubble(&state).expect("fade-in bubble");
        assert_eq!(bubble.text, "1.25s");
        assert_eq!(bubble.offset_x, 0.0);
        assert_eq!(bubble.anchor, (1.5, 40.0));
        state.fade_drag_in = Some(false);
        assert_eq!(drag_bubble(&state).unwrap().text, "2.50s");

        state.fade_preview = None;
        state.fade_drag_in = None;
        state.gain_preview = Some(crate::state::GainPreview {
            clip: 7,
            gain_db: -30.0,
        });
        let bubble = drag_bubble(&state).expect("gain bubble");
        assert_eq!(bubble.text, "−30.0 dB");
        assert_eq!(bubble.offset_x, 12.0);
        // formatDB: explicit sign for positive values, the −59.5 floor as −∞.
        assert_eq!(format_gain_db_bubble(3.04), "+3.0 dB");
        assert_eq!(format_gain_db_bubble(-16.0), "−16.0 dB");
        assert_eq!(format_gain_db_bubble(0.0), "0.0 dB");
        assert_eq!(format_gain_db_bubble(-59.5), "−∞ dB");
        assert_eq!(format_gain_db_bubble(-60.0), "−∞ dB");

        // The bubble's rect: 14 pt wider / 6 pt taller than the text, its
        // anchor 22 pt above the pointer, clamped 4 pt inside the sides and
        // 2 pt below the canvas top.
        let (x, y, w, h) = bubble_rect(100.0, 60.0, 0.0, 30.0, 12.6, 0.0, 0.0, 800.0);
        assert_eq!((w, h), (44.0, 18.6));
        assert!((x - (100.0 - 15.0 - 7.0)).abs() < 1e-4);
        assert!((y - (60.0 - 22.0 - 6.3 - 3.0)).abs() < 1e-4);
        // Near the left edge: x clamps to left + 4.
        let (x, _, _, _) = bubble_rect(2.0, 60.0, 0.0, 30.0, 12.6, 10.0, 0.0, 800.0);
        assert_eq!(x, 14.0);
        // Near the right edge: the right side clamps to left + width − 4.
        let (x, _, w, _) = bubble_rect(790.0, 60.0, 12.0, 30.0, 12.6, 0.0, 0.0, 800.0);
        assert!((x + w - 796.0).abs() < 1e-4, "{x} + {w}");
        // Above the top: y clamps to top + 2.
        let (_, y, _, _) = bubble_rect(100.0, 3.0, 0.0, 30.0, 12.6, 0.0, 20.0, 800.0);
        assert_eq!(y, 22.0);
    }

    #[test]
    fn text_width_run_counts_utf8_bytes() {
        // text_width fills TextRun::len with bytes; the gain label has a
        // 3-byte minus sign (7 chars, 9 bytes).
        assert_eq!(widgets::text_run_len("\u{2212}16.0 dB"), 10);
        assert_eq!("\u{2212}16.0 dB".chars().count(), 8);
    }

    fn preview_clip() -> ClipView {
        ClipView {
            id: 7,
            track: 0,
            kind: ClipKind::Audio,
            name: "tone".into(),
            note: None,
            start: 0.0,
            duration: 4.0,
            speed_percent: None,
            transition_in: None,
            gain_db: -3.0,
            fade_in: 0.25,
            fade_out: 0.5,
            offline: false,
            graded: false,
            tile_w: 48.0,
            selected: false,
            linked: None,
            source: None,
            film_tiles: None,
            waveform: None,
            title_text: None,
            transition_kind: None,
            freeze: false,
            reversed: false,
            text_string: None,
            fade_in_curve: "linear",
            fade_out_curve: "linear",
            linked_selected: false,
            ramp: false,
        }
    }

    #[test]
    fn fade_and_gain_drag_previews_patch_the_clip_values_drawn() {
        let timeline = TimelineView {
            tracks: Vec::new(),
            clips: vec![preview_clip()],
            markers: Vec::new(),
            duration: 4.0,
        };
        let mut state = UiState::new();
        let before = lanes_content(&timeline, &CaptionsView::default(), &state, 800.0, 0.0);
        assert_eq!(before.timeline.clips[0].gain_db, -3.0);
        assert_eq!(before.timeline.clips[0].fade_in, 0.25);
        assert_eq!(before.timeline.clips[0].fade_out, 0.5);
        assert!(before.gain_preview.is_none());

        state.fade_preview = Some(crate::state::FadePreview {
            clip: 7,
            fade_in: 1.25,
            fade_out: 2.0,
        });
        state.gain_preview = Some(crate::state::GainPreview {
            clip: 7,
            gain_db: -30.0,
        });
        let preview = lanes_content(&timeline, &CaptionsView::default(), &state, 800.0, 0.0);
        assert_eq!(preview.timeline.clips[0].fade_in, 1.25);
        assert_eq!(preview.timeline.clips[0].fade_out, 2.0);
        assert_eq!(preview.timeline.clips[0].gain_db, -30.0);
        assert_eq!(preview.gain_preview.as_ref().map(|p| p.clip), Some(7));

        // A preview for another clip leaves this one unchanged.
        state.fade_preview = Some(crate::state::FadePreview {
            clip: 8,
            fade_in: 3.0,
            fade_out: 3.0,
        });
        state.gain_preview = Some(crate::state::GainPreview {
            clip: 8,
            gain_db: 6.0,
        });
        let other = lanes_content(&timeline, &CaptionsView::default(), &state, 800.0, 0.0);
        assert_eq!(other.timeline.clips[0].fade_in, 0.25);
        assert_eq!(other.timeline.clips[0].fade_out, 0.5);
        assert_eq!(other.timeline.clips[0].gain_db, -3.0);
    }
    #[test]
    fn caption_labels_truncate_with_an_ellipsis_inside_the_block() {
        // A fixed 10 pt per character stand-in for the text measurement.
        let measure = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(truncate_label("short", 100.0, measure), "short");
        // "hello w…" is 8 chars = 80 pt; adding the next char would be 90 +
        // the ellipsis = 100? 9 chars = 90 fits, so "hello wor…" (10 chars =
        // 100) also fits exactly; 11 chars (110) does not.
        assert_eq!(truncate_label("hello world", 100.0, measure), "hello wor…");
        assert_eq!(truncate_label("hello world", 95.0, measure), "hello wo…");
        // Multibyte characters count as whole characters.
        assert_eq!(truncate_label("字幕字幕字幕", 50.0, measure), "字幕字幕…");
        // Not even one character plus the ellipsis: the ellipsis alone, and
        // when even that does not fit, nothing.
        assert_eq!(truncate_label("abc", 15.0, measure), "…");
        assert_eq!(truncate_label("abc", 5.0, measure), "");
        assert_eq!(truncate_label("abc", 0.0, measure), "");
    }
}

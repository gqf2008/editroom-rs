//! The timeline panel: the toolbar, ruler, track headers, lanes and the
//! zoom/scroll bars (TimelinePanel.swift's structure, mock `.tl`).

pub mod geometry;
pub mod lanes;
pub mod playhead;
pub mod ruler;
pub mod track_header;

use gpui::{div, prelude::*, px};

use crate::icons::Icon;
use crate::state::UiState;
use crate::theme;
use crate::view_model::TimelineView;
use crate::widgets::{self, text_action, toggle_chip, tool_key};

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// Pixels per second the ruler and lanes agree on, from the lane width the
/// canvases measure themselves (the whole cut across the lanes).
pub fn panel_pps(lane_width: f32, state: &UiState, duration: f64) -> f64 {
    state.pps(lane_width, duration)
}

/// The whole panel, `state.timeline_height` tall.
pub fn timeline_panel(timeline: &TimelineView, state: &UiState, playhead: f64) -> gpui::Div {
    div()
        .flex_none()
        .h(px(state.timeline_height))
        .bg(rgb(theme::DARK.bg))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(toolbar(state))
        .child(widgets::hairline())
        .child(body(timeline, state, playhead))
}

/// The 44px toolbar: tools in their tray on the left, the mode chips, then
/// Split / Delete / zoom-to-fit on the right (TimelineToolbar).
fn toolbar(state: &UiState) -> gpui::Div {
    div()
        .h(px(theme::TOOLBAR_HEIGHT))
        .flex_none()
        .bg(rgb(theme::DARK.panel))
        .flex()
        .items_center()
        .gap(px(8.0))
        .pl(px(12.0))
        .pr(px(12.0))
        .child(
            // The tool tray: select and cut (mock `.seg`).
            div()
                .flex()
                .gap(px(2.0))
                .p(px(3.0))
                .rounded(px(9.0))
                .bg(rgb(theme::DARK.bg))
                .child(tool_key(
                    Icon::Cursor,
                    state.tool == crate::state::Tool::Select,
                ))
                .child(tool_key(
                    Icon::Scissors,
                    state.tool == crate::state::Tool::Cut,
                )),
        )
        .child(text_action("Split"))
        .child(text_action("Delete"))
        .child(div().flex_1())
        .child(toggle_chip("Strip", true))
        .child(toggle_chip("Snap", true))
        .child(toggle_chip("Sticky", true))
        .child(toggle_chip("Skim", false))
        .child(toggle_chip("Audio", false))
        .child(
            div()
                .pl(px(8.0))
                .child(widgets::icon_button(Icon::Fit, 28.0, true)),
        )
}

/// Below the toolbar: the ruler row, then headers + lanes + right bar, then
/// the bottom bar. The ruler and the lanes are equally wide (both flanked by
/// the 176 header column and the 15 bar), so their time↔x maps agree.
fn body(timeline: &TimelineView, state: &UiState, playhead: f64) -> gpui::Div {
    let lanes_visible = state.timeline_height
        - theme::TOOLBAR_HEIGHT
        - 1.0
        - theme::RULER_HEIGHT
        - theme::RANGE_BAR_THICKNESS;
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        // Ruler row: corner + ruler + the right bar's corner.
        .child(
            div()
                .flex_none()
                .flex()
                .child(
                    div()
                        .w(px(theme::TRACK_HEADER_WIDTH))
                        .flex_none()
                        .bg(rgb(theme::DARK.panel)),
                )
                .child(ruler_row(timeline, state, playhead))
                .child(
                    div()
                        .w(px(theme::RANGE_BAR_THICKNESS))
                        .flex_none()
                        .bg(rgb(theme::DARK.panel)),
                ),
        )
        // Main row: headers + lanes + the row-zoom bar.
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(track_header::track_header_column(&timeline.tracks))
                .child(lanes_row(timeline, state, playhead))
                .child(vertical_bar(lanes_visible.max(1.0))),
        )
        .child(horizontal_bar(timeline, state))
}

/// The ruler canvas: time map from its own measured width, so ticks and the
/// playhead agree with the lanes below.
fn ruler_row(timeline: &TimelineView, state: &UiState, playhead: f64) -> impl IntoElement {
    let markers = timeline.markers.clone();
    let duration = timeline.duration;
    let state = state.clone();
    widgets::canvas_of(move |bounds, window, cx| {
        let map = crate::timeline::geometry::XMap::new(
            panel_pps(f32::from(bounds.size.width), &state, duration),
            state.scroll_x_seconds,
        );
        let content = ruler::RulerContent {
            map,
            markers: markers.clone(),
            playhead,
        };
        ruler::paint_ruler(bounds, &content, window, cx);
    })
    .flex_1()
    .h(px(theme::RULER_HEIGHT))
}

/// The lanes area (flex-1) and its canvas.
fn lanes_row(timeline: &TimelineView, state: &UiState, playhead: f64) -> impl IntoElement {
    let timeline = timeline.clone();
    let state = state.clone();
    widgets::canvas_of(move |bounds, window, cx| {
        let content =
            lanes::lanes_content(&timeline, &state, f32::from(bounds.size.width), playhead);
        lanes::paint_lanes(bounds, &content, window, cx);
    })
    .flex_1()
    .h_full()
}

/// The right column: corner, the row-zoom bar, and the bottom slot.
fn vertical_bar(lanes_visible: f32) -> impl IntoElement {
    let content_height = geometry::YLayout::new(2, 2, theme::TRACK_ROW_HEIGHT).content_height;
    div()
        .w(px(theme::RANGE_BAR_THICKNESS))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(theme::RULER_HEIGHT))
                .bg(rgb(theme::DARK.panel))
                .border_b_1()
                .border_color(theme::ink(theme::DARK.stroke_alpha)),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .border_l_1()
                .border_color(theme::ink(theme::DARK.stroke_alpha))
                .child(ruler::v_scroll_canvas(lanes_visible, content_height, 0.0)),
        )
        .child(
            div()
                .h(px(theme::RANGE_BAR_THICKNESS))
                .bg(rgb(theme::DARK.panel)),
        )
}

/// The bottom bar: header-corner spacer, the zoom bar, and the right slot.
fn horizontal_bar(timeline: &TimelineView, state: &UiState) -> impl IntoElement {
    let visible = state.zoom_seconds.unwrap_or(timeline.duration);
    let total = timeline.duration.max(visible);
    let scroll = state.scroll_x_seconds;
    div()
        .flex_none()
        .flex()
        .child(
            div()
                .w(px(theme::TRACK_HEADER_WIDTH + 1.0))
                .flex_none()
                .bg(rgb(theme::DARK.panel)),
        )
        .child(
            div()
                .flex_1()
                .border_t_1()
                .border_color(theme::ink(theme::DARK.stroke_alpha))
                .child(ruler::h_scroll_canvas(visible, total, scroll)),
        )
        .child(
            div()
                .w(px(theme::RANGE_BAR_THICKNESS))
                .flex_none()
                .bg(rgb(theme::DARK.panel)),
        )
}

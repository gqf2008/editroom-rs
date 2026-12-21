//! The timeline panel: the toolbar, ruler, track headers, lanes and the
//! zoom/scroll bars (TimelinePanel.swift's structure, mock `.tl`).
//!
//! The toolbar's tools and toggles run the editor commands from the shared
//! command table; the ruler and lanes capture the mouse for scrubbing,
//! marquee selection, clicking the cut tool and trim drags (handled by
//! `content::Workspace` against `editroom_editor::interaction`).

pub mod geometry;
pub mod lanes;
pub mod playhead;
pub mod ruler;
pub mod track_header;

use gpui::{
    Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, div, prelude::*, px,
};

use crate::content::{UiAction, Workspace, action_listener};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::state::UiState;
use crate::theme;
use crate::view_model::{CaptionsView, TimelineView};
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
#[allow(clippy::too_many_arguments)]
pub fn timeline_panel(
    timeline: &TimelineView,
    captions: &CaptionsView,
    state: &UiState,
    playhead: f64,
    enabled: &[(&'static str, bool)],
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex_none()
        .h(px(state.timeline_height))
        .bg(rgb(theme::p().bg))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(toolbar(state, enabled, cx))
        .child(widgets::hairline())
        .child(body(timeline, captions, state, playhead, cx))
}

fn command_on(enabled: &[(&'static str, bool)], id: &str) -> bool {
    enabled
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, on)| *on)
        .unwrap_or(true)
}

/// The 44px toolbar: tools in their tray on the left, the mode chips, then
/// Split / Delete / zoom-to-fit on the right (TimelineToolbar).
fn toolbar(
    state: &UiState,
    enabled: &[(&'static str, bool)],
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .h(px(theme::TOOLBAR_HEIGHT))
        .flex_none()
        .bg(rgb(theme::p().panel))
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
                .bg(rgb(theme::p().bg))
                .child(
                    tool_key(Icon::Cursor, state.tool == crate::state::Tool::Select)
                        .id("tool-select")
                        .on_click(action_listener(cx, UiAction::Command("selectTool"))),
                )
                .child(
                    tool_key(Icon::Scissors, state.tool == crate::state::Tool::Cut)
                        .id("tool-cut")
                        .on_click(action_listener(cx, UiAction::Command("cutTool"))),
                ),
        )
        .child(
            text_action(i18n::t(Key::TimelineSplit))
                .id("toolbar-split")
                .when(!command_on(enabled, "split"), |d| d.opacity(0.4))
                .on_click(action_listener(cx, UiAction::Command("split"))),
        )
        .child(
            text_action(i18n::t(Key::TimelineDelete))
                .id("toolbar-delete")
                .when(!command_on(enabled, "delete"), |d| d.opacity(0.4))
                .on_click(action_listener(cx, UiAction::Command("delete"))),
        )
        .child(div().flex_1())
        .child(
            toggle_chip(i18n::t(Key::TimelineStrip), state.filmstrips, false)
                .id("toggle-strip")
                .on_click(action_listener(cx, UiAction::Command("thumbnails"))),
        )
        .child(
            toggle_chip(i18n::t(Key::TimelineSnap), state.snapping, false)
                .id("toggle-snap")
                .on_click(action_listener(cx, UiAction::Command("snapping"))),
        )
        .child(
            toggle_chip(i18n::t(Key::TimelineSticky), state.sticky, false)
                .id("toggle-sticky")
                .on_click(action_listener(cx, UiAction::Command("sticky"))),
        )
        .child(
            toggle_chip(i18n::t(Key::TimelineSkim), state.skimming, false)
                .id("toggle-skim")
                .on_click(action_listener(cx, UiAction::Command("skimming"))),
        )
        .child(
            toggle_chip(i18n::t(Key::TimelineAudio), state.audio_scrubbing, true)
                .id("toggle-audio")
                .on_click(action_listener(cx, UiAction::Command("audioScrubbing"))),
        )
        .child(
            div().pl(px(8.0)).child(
                widgets::icon_button(Icon::Fit, 28.0, true)
                    .id("toolbar-fit")
                    .on_click(action_listener(cx, UiAction::Command("zoomToFit"))),
            ),
        )
}

/// Below the toolbar: the ruler row, then headers + lanes + right bar, then
/// the bottom bar. The ruler and the lanes are equally wide (both flanked by
/// the 176 header column and the 15 bar), so their time↔x maps agree.
fn body(
    timeline: &TimelineView,
    captions: &CaptionsView,
    state: &UiState,
    playhead: f64,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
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
                    // The corner over the header column: the ruler's bottom
                    // hairline continues across it (the header column below
                    // no longer draws its own corner).
                    div()
                        .w(px(theme::TRACK_HEADER_WIDTH))
                        .flex_none()
                        .bg(rgb(theme::p().panel))
                        .border_b_1()
                        .border_color(theme::ink(theme::p().stroke_alpha)),
                )
                .child(ruler_row(timeline, state, playhead, cx))
                .child(
                    div()
                        .w(px(theme::RANGE_BAR_THICKNESS))
                        .flex_none()
                        .bg(rgb(theme::p().panel)),
                ),
        )
        // Main row: headers + lanes + the row-zoom bar.
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(track_header::track_header_column(
                    &timeline.tracks,
                    captions,
                    state,
                    cx,
                ))
                .child(lanes_row(timeline, captions, state, playhead, cx))
                .child(vertical_bar(lanes_visible.max(1.0))),
        )
        .child(horizontal_bar(timeline, state))
}

/// The ruler canvas: time map from its own measured width, so ticks and the
/// playhead agree with the lanes below. The wrapping div takes the mouse
/// (scrubbing, marker clicks) and the canvas records its bounds.
fn ruler_row(
    timeline: &TimelineView,
    state: &UiState,
    playhead: f64,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let markers = timeline.markers.clone();
    let duration = timeline.duration;
    let state = state.clone();
    let bounds_slot = state.ruler_bounds.clone();
    let canvas = widgets::canvas_of(move |bounds, window, cx| {
        if let Ok(mut slot) = bounds_slot.lock() {
            *slot = Some(bounds);
        }
        let map = crate::timeline::geometry::XMap::new(
            panel_pps(f32::from(bounds.size.width), &state, duration),
            state.scroll_x_seconds,
        );
        let content = ruler::RulerContent {
            map,
            markers: markers.clone(),
            playhead,
            skim: state.skim_time,
        };
        ruler::paint_ruler(bounds, &content, window, cx);
    });
    div()
        .id("ruler-area")
        .flex()
        .flex_1()
        .h(px(theme::RULER_HEIGHT))
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _window, cx| {
            this.on_timeline_scroll(event, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                this.on_ruler_down(event, window, cx)
            }),
        )
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            this.on_ruler_move(event, window, cx)
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, event: &MouseUpEvent, window, cx| {
                this.on_ruler_up(event, window, cx)
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, event: &MouseUpEvent, window, cx| {
                this.on_ruler_up(event, window, cx)
            }),
        )
        .child(canvas.flex_1().h_full())
}

/// The lanes area (flex-1) and its canvas. The wrapper div takes the mouse:
/// clip clicks, cut-tool clicks, edge trim drags, marquee selection.
fn lanes_row(
    timeline: &TimelineView,
    captions: &CaptionsView,
    state: &UiState,
    playhead: f64,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let timeline = timeline.clone();
    let captions = captions.clone();
    let state = state.clone();
    let bounds_slot = state.lane_bounds.clone();
    let canvas = widgets::canvas_of(move |bounds, window, cx| {
        if let Ok(mut slot) = bounds_slot.lock() {
            *slot = Some(bounds);
        }
        let content = lanes::lanes_content(
            &timeline,
            &captions,
            &state,
            f32::from(bounds.size.width),
            playhead,
        );
        lanes::paint_lanes(bounds, &content, window, cx);
    });
    div()
        .id("lanes-area")
        .flex()
        .flex_1()
        .h_full()
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _window, cx| {
            this.on_timeline_scroll(event, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                this.on_lanes_down(event, window, cx)
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                this.on_lanes_right_down(event, cx)
            }),
        )
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            this.on_lanes_move(event, window, cx)
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, event: &MouseUpEvent, window, cx| {
                this.on_lanes_up(event, window, cx)
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, event: &MouseUpEvent, window, cx| {
                this.on_lanes_up_out(event, window, cx)
            }),
        )
        .child(canvas.flex_1().h_full())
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
                .bg(rgb(theme::p().panel))
                .border_b_1()
                .border_color(theme::ink(theme::p().stroke_alpha)),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .border_l_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
                .child(ruler::v_scroll_canvas(lanes_visible, content_height, 0.0)),
        )
        .child(
            div()
                .h(px(theme::RANGE_BAR_THICKNESS))
                .bg(rgb(theme::p().panel)),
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
                .bg(rgb(theme::p().panel)),
        )
        .child(
            div()
                .flex_1()
                .border_t_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
                .child(ruler::h_scroll_canvas(visible, total, scroll)),
        )
        .child(
            div()
                .w(px(theme::RANGE_BAR_THICKNESS))
                .flex_none()
                .bg(rgb(theme::p().panel)),
        )
}

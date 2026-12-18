//! The viewer column: the black watching area with the frame fitted inside,
//! the transport bar under it, and the first-launch drop prompt when the
//! project is empty (PreviewView.swift + the mock's `.viewer`).

use gpui::{Context, SharedString, div, img, prelude::*, px, relative};

use crate::content::{UiAction, Workspace, action_listener};
use crate::icons::Icon;
use crate::theme;
use crate::view_model::{PlayerStatsView, TransportState};
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// The whole viewer column (between the media panel and the inspector).
pub fn preview_panel(
    transport: &TransportState,
    empty: bool,
    stats: Option<&PlayerStatsView>,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(rgb(theme::DARK.bg))
        .flex()
        .flex_col()
        .pt(px(16.0))
        .px(px(16.0))
        .child(viewer_frame(transport, empty))
        .child(transport_bar(transport, stats, cx))
}

/// The fitted picture (16:9 stub frame), centred; when the project is empty,
/// the dashed first-launch prompt instead.
fn viewer_frame(transport: &TransportState, empty: bool) -> gpui::Div {
    let mut frame = div()
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center();
    if empty {
        frame = frame.child(empty_prompt());
        return frame;
    }
    if let Some(image) = transport.frame.clone() {
        // The frame is fitted into the black area (the original letterboxes);
        // the bars it leaves read as the same black, so the corners rounding
        // the element's bounds stay invisible.
        frame = frame.child(
            div()
                .size_full()
                .rounded(px(4.0))
                .overflow_hidden()
                .child(img(image).size_full().object_fit(gpui::ObjectFit::Contain))
                .when_some(transport.overlay_text.clone(), |d, text| {
                    // The V2 title clip, burned into the picture while the
                    // playhead is inside it (mock: bottom 16%, 30px, 600).
                    // The fit is height-bound at the default window, so a
                    // fraction of the frame maps onto the picture.
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(0.735))
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .text_size(px(30.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xFFFFFF))
                                    .child(SharedString::from(text)),
                            ),
                    )
                }),
        );
    }
    frame
}

/// The dashed drop area with the film frame and arrow
/// (EmptyViewerPrompt, PreviewView.swift:479–535).
fn empty_prompt() -> impl IntoElement {
    let width = 560.0_f32;
    div()
        .w(px(width))
        .h(px(300.0))
        .rounded(px(16.0))
        .border_dashed()
        .border_1()
        .border_color(rgb(theme::DARK.outline))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.0))
        .child(film_frame_glyph())
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::DARK.text))
                .child("Drop video, audio or images anywhere"),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(theme::DARK.text_faint))
                .child("or press ⌘I to import  ·  MP4, MOV, MKV, WebM, WAV, MP3, JPG, PNG"),
        )
}

/// The film-frame + arrow glyph from the empty prompt (Canvas, 74pt wide).
fn film_frame_glyph() -> impl IntoElement {
    widgets::canvas_of(|bounds, window, _cx| {
        let s = f32::from(bounds.size.width) / 74.0;
        let p = |x: f32, y: f32| gpui::point(bounds.left() + px(x * s), bounds.top() + px(y * s));
        let faint = rgb(theme::DARK.text_faint);
        let text = rgb(theme::DARK.text);
        // The frame with its sprocket marks (EmptyViewerPrompt's Canvas).
        let stroke = || {
            gpui::PathStyle::Stroke(gpui::StrokeOptions {
                line_width: 1.3 * s,
                line_cap: gpui::LineCap::Round,
                line_join: gpui::LineJoin::Round,
                miter_limit: 4.0,
            })
        };
        let mut b = gpui::PathBuilder::stroke(px(1.3 * s));
        b.style = stroke();
        b.move_to(p(1.0, 9.0));
        b.line_to(p(59.0, 9.0));
        b.line_to(p(59.0, 49.0));
        b.line_to(p(1.0, 49.0));
        b.close();
        for y in [17.0, 41.0] {
            b.move_to(p(1.0, y));
            b.line_to(p(59.0, y));
        }
        for x in [9.0, 19.0, 29.0, 39.0, 49.0] {
            b.move_to(p(x, 9.0));
            b.line_to(p(x, 17.0));
            b.move_to(p(x, 41.0));
            b.line_to(p(x, 49.0));
        }
        if let Ok(path) = b.build() {
            window.paint_path(path, faint);
        }
        // The drop arrow.
        let mut b = gpui::PathBuilder::stroke(px(1.3 * s));
        b.style = stroke();
        b.move_to(p(66.0, 4.0));
        b.line_to(p(66.0, 24.0));
        b.move_to(p(59.0, 17.0));
        b.line_to(p(66.0, 24.0));
        b.line_to(p(73.0, 17.0));
        if let Ok(path) = b.build() {
            window.paint_path(path, text);
        }
    })
    .h(px(70.0))
    .w(px(96.0))
}

/// The transport bar: timecode left, play keys centred, loop/meter/Fit/full
/// screen right (TransportBar, PreviewView.swift:369–437; mock `.transport`).
pub fn transport_bar(
    transport: &TransportState,
    stats: Option<&PlayerStatsView>,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let now = crate::timeline::geometry::timecode(transport.position, transport.fps);
    let total = crate::timeline::geometry::timecode(transport.duration, transport.fps);
    div()
        .h(px(theme::TRANSPORT_HEIGHT))
        .flex()
        .items_center()
        .w_full()
        .child(
            // Left: the timecodes.
            div()
                .flex_1()
                .flex()
                .items_baseline()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .font_family(theme::MONO)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::DARK.text))
                        .child(SharedString::from(now)),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_family(theme::MONO)
                        .text_color(rgb(theme::DARK.text_faint))
                        .child(SharedString::from(format!("/ {total}"))),
                ),
        )
        .child(
            // Centre: the five keys, close together like the reference.
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    // The original's transport row: Previous Edit, Back One
                    // Frame, Play/Pause, Forward One Frame, Next Edit
                    // (PreviewView.swift:422–429).
                    widgets::icon_button(Icon::ToStart, 32.0, true)
                        .id("transport-prev-edit")
                        .on_click(action_listener(cx, UiAction::Command("previousEdit"))),
                )
                .child(
                    widgets::icon_button(Icon::StepBack, 32.0, true)
                        .id("transport-back")
                        .on_click(action_listener(cx, UiAction::Command("stepBack"))),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .id("transport-play")
                        .on_click(action_listener(cx, UiAction::Command("playPause")))
                        .child(play_button(transport.playing)),
                )
                .child(
                    widgets::icon_button(Icon::StepForward, 32.0, true)
                        .id("transport-forward")
                        .on_click(action_listener(cx, UiAction::Command("stepForward"))),
                )
                .child(
                    widgets::icon_button(Icon::ToEnd, 32.0, true)
                        .id("transport-next-edit")
                        .on_click(action_listener(cx, UiAction::Command("nextEdit"))),
                ),
        )
        .child(
            // Right: loop, meter, Fit, full screen.
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(10.0))
                .child(
                    widgets::icon_button(Icon::Repeat, 28.0, transport.loop_on)
                        .id("transport-loop")
                        .on_click(action_listener(cx, UiAction::Command("loop"))),
                )
                .child(widgets::level_meter(0, 0, 8))
                .when_some(stats, |right, s| {
                    // Playback quality counters (`Playback::stats()`):
                    // frames shown/late and audio underruns, plus late p50/p95.
                    right.child(
                        div()
                            .text_size(px(9.5))
                            .font_family(theme::MONO)
                            .text_color(rgb(theme::DARK.text_faint))
                            .child(SharedString::from(format!(
                                "f {}/{} late | a{} | u{} | p50 {:.0} p95 {:.0} ms",
                                s.frames_shown,
                                s.frames_late,
                                s.audio_underruns,
                                s.unsupported_clips,
                                s.lateness_p50_ms,
                                s.lateness_p95_ms
                            ))),
                    )
                })
                .child(
                    fit_pill()
                        .id("transport-fit")
                        .on_click(action_listener(cx, UiAction::Command("zoomToFit"))),
                )
                .child(
                    widgets::icon_button(Icon::Fullscreen, 28.0, true)
                        .id("transport-fullscreen")
                        .on_click(action_listener(cx, UiAction::Command("fullScreenViewer"))),
                ),
        )
}

/// The white circular play key inside its dark ring (PlayButton).
fn play_button(playing: bool) -> impl IntoElement {
    div()
        .size(px(56.0))
        .rounded_full()
        .bg(rgb(theme::DARK.transport))
        .border_1()
        .border_color(theme::ink(0.05))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(theme::PLAY_BUTTON_SIZE))
                .rounded_full()
                .bg(rgb(theme::DARK.text))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(playing, |d| {
                            d.child(crate::icons::icon(
                                Icon::Pause,
                                16.0,
                                rgb(theme::DARK.on_text),
                            ))
                        })
                        .when(!playing, |d| {
                            d.child(crate::icons::icon(
                                Icon::Play,
                                16.0,
                                rgb(theme::DARK.on_text),
                            ))
                        }),
                ),
        )
}

/// The Fit zoom pill with its chevron (TransportBar's Menu label: height 24,
/// radius 6, `Theme.field`, 11.5 medium, padding 8, chevron 7.5).
fn fit_pill() -> gpui::Div {
    div()
        .h(px(24.0))
        .px(px(8.0))
        .gap(px(4.0))
        .rounded(px(6.0))
        .bg(rgb(theme::DARK.field))
        .flex()
        .items_center()
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(theme::DARK.text_dim))
        .child("Fit")
        .child(crate::icons::icon(
            Icon::ChevronDown,
            7.5,
            rgb(theme::DARK.text_dim),
        ))
}

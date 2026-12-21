//! The viewer column: the black watching area with the frame fitted inside,
//! the transport bar under it, and the first-launch drop prompt when the
//! project is empty (PreviewView.swift + the mock's `.viewer`).

use gpui::{Context, MouseButton, SharedString, div, img, prelude::*, px, relative};

use crate::content::{UiAction, Workspace, action_listener};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::state::UiState;
use crate::theme;
use crate::view_model::{PlayerStatsView, TransportState};
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// The viewer zoom menu's choices (original `TransportBar.zooms`):
/// `(label, zoom)` — `None` fits the picture to the viewer, the rest are
/// fractions of 100 % (one frame pixel per screen pixel).
pub const VIEWER_ZOOMS: [Option<f64>; 5] = [None, Some(0.25), Some(0.5), Some(1.0), Some(2.0)];

/// The zoom's label: the localized Fit text for `None`, otherwise the
/// language-neutral percentage ("25%", "50%", "100%", "200%").
pub fn viewer_zoom_label(zoom: Option<f64>) -> String {
    match zoom {
        None => i18n::t(Key::PreviewFit).to_string(),
        Some(z) => format!("{:.0}%", (z * 100.0).round()),
    }
}

/// The picture's size in points for a viewer zoom (original `PreviewView`:
/// `w = project.width * zoom / backingScale`, `h = w / aspect`; 100 % is
/// one frame pixel per screen pixel). `None` for Fit (or a non-positive /
/// non-finite zoom, or a project without dimensions): the picture then fits
/// the viewer as before.
pub fn viewer_picture_size(
    project_width: u32,
    project_height: u32,
    zoom: Option<f64>,
    scale: f32,
) -> Option<(f32, f32)> {
    let zoom = zoom.filter(|z| z.is_finite() && *z > 0.0)?;
    if project_width == 0 || project_height == 0 {
        return None;
    }
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale)
    } else {
        1.0
    };
    let w = f64::from(project_width) * zoom / scale;
    let h = w * f64::from(project_height) / f64::from(project_width);
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    Some((w as f32, h as f32))
}

/// The whole viewer column (between the media panel and the inspector).
#[allow(clippy::too_many_arguments)]
pub fn preview_panel(
    transport: &TransportState,
    empty: bool,
    stats: Option<&PlayerStatsView>,
    project_width: u32,
    project_height: u32,
    ui: &UiState,
    scale: f32,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(rgb(theme::p().bg))
        .flex()
        .flex_col()
        .pt(px(16.0))
        .px(px(16.0))
        .child(viewer_frame(
            transport,
            empty,
            project_width,
            project_height,
            ui,
            scale,
            cx,
        ))
        .child(transport_bar(transport, stats, ui, cx))
}

/// The fitted picture (16:9 stub frame), centred; when the project is empty,
/// the dashed first-launch prompt instead. A viewer zoom draws the picture
/// `project.width * zoom / scale` points wide (original `PreviewView`):
/// larger than the viewer it scrolls (pans) inside the black area, smaller
/// it stays centred.
#[allow(clippy::too_many_arguments)]
fn viewer_frame(
    transport: &TransportState,
    empty: bool,
    project_width: u32,
    project_height: u32,
    ui: &UiState,
    scale: f32,
    _cx: &mut Context<Workspace>,
) -> gpui::Div {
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
        let overlay = transport.overlay_text.clone();
        if let Some((w, h)) =
            viewer_picture_size(project_width, project_height, ui.viewer_zoom, scale)
        {
            frame = frame.child(
                // The scroll container is a flex box so the content frame
                // below grows to max(viewer, picture): the picture is
                // centred while it fits and scrolls (pans both ways) when it
                // outgrows the viewer (original `ScrollView` around
                // `viewer.frame(minWidth: geo.size.width, ...)`).
                div()
                    .id("viewer-scroll")
                    .size_full()
                    .flex()
                    .overflow_scroll()
                    .child(
                        div()
                            .flex_none()
                            .min_w_full()
                            .min_h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(w))
                                    .h(px(h))
                                    .rounded(px(4.0))
                                    .overflow_hidden()
                                    .child(
                                        img(image).size_full().object_fit(gpui::ObjectFit::Contain),
                                    )
                                    .when_some(overlay, |d, text| d.child(title_overlay(text))),
                            ),
                    ),
            );
        } else {
            // The frame is fitted into the black area (the original
            // letterboxes); the bars it leaves read as the same black, so
            // the corners rounding the element's bounds stay invisible.
            frame = frame.child(
                div()
                    .size_full()
                    .rounded(px(4.0))
                    .overflow_hidden()
                    .child(img(image).size_full().object_fit(gpui::ObjectFit::Contain))
                    .when_some(overlay, |d, text| d.child(title_overlay(text))),
            );
        }
    }
    frame
}

/// The V2 title clip burned into the picture while the playhead is inside
/// it (mock: bottom 16 %, 30 px, 600); a fraction of the frame maps onto
/// the picture.
fn title_overlay(text: String) -> gpui::Div {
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
        )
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
        .border_color(rgb(theme::p().outline))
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
                .text_color(rgb(theme::p().text))
                .child(i18n::t(Key::PreviewDrop)),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text_faint))
                .child(i18n::t(Key::PreviewImportHint)),
        )
}

/// The film-frame + arrow glyph from the empty prompt (Canvas, 74pt wide).
fn film_frame_glyph() -> impl IntoElement {
    widgets::canvas_of(|bounds, window, _cx| {
        let s = f32::from(bounds.size.width) / 74.0;
        let p = |x: f32, y: f32| gpui::point(bounds.left() + px(x * s), bounds.top() + px(y * s));
        let faint = rgb(theme::p().text_faint);
        let text = rgb(theme::p().text);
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
    ui: &UiState,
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
                        .text_color(rgb(theme::p().text))
                        .child(SharedString::from(now)),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_family(theme::MONO)
                        .text_color(rgb(theme::p().text_faint))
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
                            .text_color(rgb(theme::p().text_faint))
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
                    // The Fit pill opens the viewer zoom menu (Fit / 25 % /
                    // 50 % / 100 % / 200 %, original `TransportBar`'s Menu).
                    div()
                        .relative()
                        .child(
                            crate::tooltip::with_tooltip(
                                fit_pill(viewer_zoom_label(ui.viewer_zoom))
                                    .id("transport-fit")
                                    .cursor(gpui::CursorStyle::PointingHand),
                                i18n::t(Key::TooltipViewerZoom),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(
                                    |this: &mut Workspace,
                                     _event: &gpui::MouseDownEvent,
                                     _window,
                                     cx| {
                                        // Toggling here stops the root's
                                        // click-elsewhere handler from closing
                                        // the menu it just opened, so the pill
                                        // settles the transient editors itself
                                        // (marker panel, gain edit, tab menu).
                                        cx.stop_propagation();
                                        this.fit_pill_press_core();
                                        cx.notify();
                                    },
                                ),
                            ),
                        )
                        .when(ui.viewer_zoom_menu_open, |wrap| {
                            wrap.child(viewer_zoom_menu(ui, cx))
                        }),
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
        .bg(rgb(theme::p().transport))
        .border_1()
        .border_color(theme::ink(0.05))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(theme::PLAY_BUTTON_SIZE))
                .rounded_full()
                .bg(rgb(theme::p().text))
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
                                rgb(theme::p().on_text),
                            ))
                        })
                        .when(!playing, |d| {
                            d.child(crate::icons::icon(
                                Icon::Play,
                                16.0,
                                rgb(theme::p().on_text),
                            ))
                        }),
                ),
        )
}

/// The Fit zoom pill with its chevron (TransportBar's Menu label: height 24,
/// radius 6, `Theme.field`, 11.5 medium, padding 8, chevron 7.5).
fn fit_pill(label: String) -> gpui::Div {
    div()
        .h(px(24.0))
        .px(px(8.0))
        .gap(px(4.0))
        .rounded(px(6.0))
        .bg(rgb(theme::p().field))
        .flex()
        .items_center()
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(theme::p().text_dim))
        .child(SharedString::from(label))
        .child(crate::icons::icon(
            Icon::ChevronDown,
            7.5,
            rgb(theme::p().text_dim),
        ))
}

/// The Fit pill's zoom menu (original `TransportBar`'s `Menu`): Fit / 25 % /
/// 50 % / 100 % / 200 %, opening above the pill. Its laid-out bounds are
/// recorded so a click outside (or Esc) closes it.
fn viewer_zoom_menu(ui: &UiState, cx: &mut Context<Workspace>) -> gpui::Stateful<gpui::Div> {
    let mut menu = div()
        .id("viewer-zoom-menu")
        .absolute()
        .right(px(0.0))
        .bottom(px(30.0))
        .w(px(120.0))
        .p(px(4.0))
        .rounded(px(8.0))
        .bg(rgb(theme::p().panel))
        .border_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(widgets::bounds_slot(ui.viewer_zoom_menu_bounds.clone()));
    for (index, zoom) in VIEWER_ZOOMS.into_iter().enumerate() {
        let selected = zoom == ui.viewer_zoom;
        menu = menu.child(
            div()
                .id(SharedString::from(format!("viewer-zoom-{index}")))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .text_color(rgb(if selected {
                    theme::p().text
                } else {
                    theme::p().text_dim
                }))
                .when(selected, |item| item.bg(theme::ink(theme::p().hover_alpha)))
                .child(SharedString::from(viewer_zoom_label(zoom)))
                .child(div().flex_1())
                .when(selected, |item| {
                    item.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme::p().text))
                            .child("✓"),
                    )
                })
                .on_click(action_listener(cx, UiAction::SetViewerZoom(zoom))),
        );
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_zoom_sizes_the_picture_from_project_pixels_and_scale() {
        // 100 % is one frame pixel per screen pixel: a 1920×1080 project
        // on a 2× display is 960×540 pt; 50 % halves it, 200 % doubles it.
        assert_eq!(
            viewer_picture_size(1920, 1080, Some(1.0), 2.0),
            Some((960.0, 540.0))
        );
        assert_eq!(
            viewer_picture_size(1920, 1080, Some(0.5), 2.0),
            Some((480.0, 270.0))
        );
        assert_eq!(
            viewer_picture_size(1920, 1080, Some(2.0), 2.0),
            Some((1920.0, 1080.0))
        );
        assert_eq!(
            viewer_picture_size(1920, 1080, Some(0.25), 1.0),
            Some((480.0, 270.0))
        );
        // A tall project keeps its aspect: h = w * height / width.
        let (w, h) = viewer_picture_size(1080, 1920, Some(1.0), 2.0).expect("portrait size");
        assert!((w - 540.0).abs() < 1e-4);
        assert!((h - 960.0).abs() < 1e-4);
        // Fit, zero/negative/NaN zooms and missing dimensions all fall back
        // to the fitted layout; a degenerate scale counts as 1.
        assert_eq!(viewer_picture_size(1920, 1080, None, 2.0), None);
        assert_eq!(viewer_picture_size(1920, 1080, Some(0.0), 2.0), None);
        assert_eq!(viewer_picture_size(1920, 1080, Some(-1.0), 2.0), None);
        assert_eq!(viewer_picture_size(1920, 1080, Some(f64::NAN), 2.0), None);
        assert_eq!(viewer_picture_size(0, 1080, Some(1.0), 2.0), None);
        assert_eq!(
            viewer_picture_size(1920, 1080, Some(1.0), 0.0),
            Some((1920.0, 1080.0))
        );
    }

    #[test]
    fn viewer_zoom_labels_are_fit_or_neutral_percentages() {
        assert_eq!(viewer_zoom_label(None), i18n::t(Key::PreviewFit));
        assert_eq!(viewer_zoom_label(Some(0.25)), "25%");
        assert_eq!(viewer_zoom_label(Some(0.5)), "50%");
        assert_eq!(viewer_zoom_label(Some(1.0)), "100%");
        assert_eq!(viewer_zoom_label(Some(2.0)), "200%");
        // The menu's five choices are Fit, 25 %, 50 %, 100 %, 200 %.
        assert_eq!(
            VIEWER_ZOOMS,
            [None, Some(0.25), Some(0.5), Some(1.0), Some(2.0)]
        );
    }
}

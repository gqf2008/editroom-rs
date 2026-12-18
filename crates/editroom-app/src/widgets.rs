//! Shared controls: icon buttons, pills, chips, sliders, hairlines, the
//! colour wheel and the text-painting helpers the canvases use. Ports of the
//! originals in Theme.swift / TimelinePanel.swift / InspectorView.swift, at
//! the mock's sizes.

use gpui::{
    App, Font, FontWeight, Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point,
    SharedString, StrokeOptions, TextAlign, Window, div, prelude::*, px, relative,
};

use crate::{icons::Icon, theme};

// ---- text painting (for canvas callbacks) -----------------------------------

/// Shapes and paints one line of text at `origin` (top-left). The canvases
/// (ruler, clip labels) draw through here; divs use `.child()` instead.
pub fn paint_text(
    window: &mut Window,
    _cx: &mut App,
    text: &str,
    origin: Point<Pixels>,
    size: f32,
    mono: bool,
    weight: FontWeight,
    color: Hsla,
) {
    let font = Font {
        family: SharedString::from(if mono { theme::MONO } else { theme::SANS }),
        weight,
        ..Default::default()
    };
    let run = gpui::TextRun {
        len: text.chars().count(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let lines = window.text_system().shape_text(
        SharedString::from(text.to_string()),
        px(size),
        &[run],
        None,
        None,
    );
    if let Ok(mut lines) = lines {
        if let Some(line) = lines.first_mut() {
            let _ = line.paint(origin, px(size * 1.2), TextAlign::Left, None, window, _cx);
        }
    }
}

/// A stroked line between two points in a canvas callback.
pub fn paint_line(
    window: &mut Window,
    from: Point<Pixels>,
    to: Point<Pixels>,
    width: f32,
    color: Hsla,
) {
    let mut b = PathBuilder::stroke(px(width));
    b.move_to(from);
    b.line_to(to);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

// ---- layout atoms ------------------------------------------------------------

/// The 1pt separator (`Hairline`, solid #1F1F1F on dark so it reads the same
/// over panels and over the viewer).
pub fn hairline() -> gpui::Div {
    div().h(px(1.0)).w_full().bg(rgb(theme::HAIRLINE_SOLID))
}

/// Vertical hairline.
pub fn hairline_v() -> gpui::Div {
    div().w(px(1.0)).h_full().bg(rgb(theme::HAIRLINE_SOLID))
}

/// A fainter, stroke-alpha hairline (Theme.stroke = ink 0.085).
pub fn stroke_line() -> gpui::Div {
    div()
        .h(px(1.0))
        .w_full()
        .bg(theme::ink(theme::DARK.stroke_alpha))
}

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// Small spaced-out section label: 10px semibold caps (`.lbl` / Theme.label()).
pub fn section_label(text: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(SharedString::from(theme::label_tracked(text)))
}

// ---- buttons -----------------------------------------------------------------

/// Square icon button: 28×28, radius 7, glyph at 0.46 of the box
/// (IconButton, Theme.swift:271–300). Static this stage (no hover states).
pub fn icon_button(icon: Icon, size: f32, enabled: bool) -> impl IntoElement {
    let glyph = size * 0.46;
    let color = if enabled {
        rgb(theme::DARK.text_dim)
    } else {
        theme::ink(0.35)
    };
    div()
        .size(px(size))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::icons::icon(icon, glyph, color))
}

/// The white pill in the title bar ("Export", mock `.export`).
pub fn pill_prominent(text: &'static str) -> impl IntoElement {
    div()
        .h(px(28.0))
        .px(px(16.0))
        .rounded(px(14.0))
        .bg(rgb(theme::DARK.text))
        .text_color(rgb(theme::DARK.on_text))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .child(text)
}

/// Plain text command ("Split", "Delete", TimelinePanel.swift:172–195).
pub fn text_action(text: &'static str) -> impl IntoElement {
    div()
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::DARK.text_dim))
        .flex()
        .items_center()
        .child(text)
}

/// Labelled on/off chip ("Snap", "Sticky", "Skim"): on shows the accent dot
/// and dim type; off is faint (ToggleChip, TimelinePanel.swift:145–169).
pub fn toggle_chip(text: &'static str, on: bool) -> impl IntoElement {
    div()
        .h(px(24.0))
        .px(px(10.0))
        .gap(px(6.0))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .when(on, |d| {
            d.child(
                div()
                    .size(px(5.0))
                    .rounded_full()
                    .bg(rgb(theme::DARK.accent)),
            )
        })
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if on {
            rgb(theme::DARK.text_dim)
        } else {
            rgb(theme::DARK.text_faint)
        })
        .child(text)
}

/// One key of the tool selector: 30×24 in the rounded tray (ToolKey).
pub fn tool_key(icon: Icon, on: bool) -> impl IntoElement {
    let color = if on {
        rgb(theme::DARK.text)
    } else {
        rgb(theme::DARK.text_dim)
    };
    div()
        .w(px(30.0))
        .h(px(24.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| {
            d.bg(rgb(theme::DARK.raised))
                .border_1()
                .border_color(theme::ink(0.1))
        })
        .child(crate::icons::icon(icon, 12.0, color))
}

/// The little square keys in track headers (MiniKey): 20×20, field fill.
pub fn mini_key(content: MiniKeyContent) -> impl IntoElement {
    let (label, icon, on) = match content {
        MiniKeyContent::Letter(l, on) => (Some(l), None, on),
        MiniKeyContent::Icon(i, on) => (None, Some(i), on),
    };
    let color = if on {
        rgb(theme::DARK.on_text).opacity(0.85)
    } else {
        rgb(theme::DARK.text_dim)
    };
    div()
        .size(px(20.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(theme::DARK.field))
        .when(on, |d| d.bg(rgb(theme::DARK.text)))
        .text_size(px(10.0))
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .children(label.map(SharedString::from))
        .children(icon.map(|i| crate::icons::icon(i, 9.5, color)))
}

/// What a MiniKey shows: a letter (M, S) or a line icon (eye, lock).
pub enum MiniKeyContent {
    Letter(&'static str, bool),
    Icon(Icon, bool),
}

/// The gain pill in audio track headers ("−3.0", GainPill).
pub fn gain_pill(text: &str) -> impl IntoElement {
    div()
        .h(px(22.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .bg(rgb(theme::DARK.field))
        .flex()
        .items_center()
        .text_size(px(10.0))
        .font_family(theme::MONO)
        .text_color(rgb(theme::DARK.text_dim))
        .child(SharedString::from(text.to_string()))
}

// ---- inspector pieces ----------------------------------------------------------

/// A transform row: label, track with needle, mono value (mock `.row`).
pub fn slider_row(label: &'static str, value: &str, needle: f32) -> impl IntoElement {
    div()
        .h(px(30.0))
        .gap(px(10.0))
        .flex()
        .items_center()
        .child(
            div()
                .w(px(64.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::DARK.text_dim))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .h(px(30.0))
                .relative()
                .child(
                    // The 2px track.
                    div()
                        .absolute()
                        .left_0()
                        .top(px(14.0))
                        .w_full()
                        .h(px(2.0))
                        .rounded(px(1.0))
                        .bg(rgb(0x2A2A2A)),
                )
                .child(
                    // The filled part up to the needle.
                    div()
                        .absolute()
                        .left_0()
                        .top(px(14.0))
                        .w(relative(needle.clamp(0.0, 1.0)))
                        .h(px(2.0))
                        .rounded(px(1.0))
                        .bg(rgb(0x4A4A4A)),
                )
                .child(
                    // The 14px thumb.
                    div()
                        .absolute()
                        .left(relative(needle.clamp(0.0, 1.0)))
                        .top(px(8.0))
                        .size(px(14.0))
                        .rounded_full()
                        .bg(rgb(theme::DARK.text)),
                ),
        )
        .child(
            div()
                .w(px(52.0))
                .text_align(TextAlign::Right)
                .text_size(px(11.0))
                .font_family(theme::MONO)
                .text_color(rgb(theme::DARK.text_dim))
                .child(SharedString::from(value.to_string())),
        )
}

/// A big playback readout: `200%` in mono with a small unit, a rule and a
/// caps label (mock `.ro`).
pub fn readout(value: &str, unit: &'static str, label: &'static str) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(2.0))
                .text_size(px(22.0))
                .font_family(theme::MONO)
                .text_color(rgb(theme::DARK.text))
                .child(value.to_string())
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child(unit),
                ),
        )
        .child(div().h(px(1.0)).bg(rgb(0x2E2E2E)).mt(px(7.0)).mb(px(5.0)))
        .child(section_label(label, rgb(theme::DARK.text_faint)))
}

/// One colour wheel: a hue ring drawn as short arc segments, a dark disc and
/// the white knob (mock `.wheel .ring`; the real one is a conic gradient,
/// which GPUI 0.3.0 has no primitive for).
pub fn color_wheel(knob: (f32, f32)) -> impl IntoElement {
    div()
        .size(px(72.0))
        .rounded_full()
        .child(
            canvas_of(move |bounds, window, _cx| {
                let cx = f32::from(bounds.left()) + f32::from(bounds.size.width) / 2.0;
                let cy = f32::from(bounds.top()) + f32::from(bounds.size.height) / 2.0;
                let outer = 34.0;
                let inner = 28.0;
                // 48 segments around the ring, hue following the angle.
                let steps = 48;
                for i in 0..steps {
                    let a0 = (i as f32 / steps as f32) * std::f32::consts::TAU;
                    let a1 = ((i + 1) as f32 / steps as f32) * std::f32::consts::TAU;
                    let hue = gpui::hsla(a0 / std::f32::consts::TAU, 0.75, 0.62, 1.0);
                    let mut b = PathBuilder::fill();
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
                // The dark disc.
                let mut b = PathBuilder::fill();
                b.move_to(gpui::point(px(cx + inner), px(cy)));
                b.arc_to(
                    gpui::point(px(inner), px(inner)),
                    px(0.0),
                    false,
                    false,
                    gpui::point(px(cx - inner), px(cy)),
                );
                b.arc_to(
                    gpui::point(px(inner), px(inner)),
                    px(0.0),
                    false,
                    false,
                    gpui::point(px(cx + inner), px(cy)),
                );
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, gpui::black());
                }
                // The knob.
                let kx = cx + (knob.0 - 0.5) * 2.0 * inner * 0.75;
                let ky = cy + (knob.1 - 0.5) * 2.0 * inner * 0.75;
                let mut b = PathBuilder::fill();
                b.move_to(gpui::point(px(kx + 4.5), px(ky)));
                b.arc_to(
                    gpui::point(px(4.5), px(4.5)),
                    px(0.0),
                    false,
                    false,
                    gpui::point(px(kx - 4.5), px(ky)),
                );
                b.arc_to(
                    gpui::point(px(4.5), px(4.5)),
                    px(0.0),
                    false,
                    false,
                    gpui::point(px(kx + 4.5), px(ky)),
                );
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, gpui::white());
                }
            })
            .size_full(),
        )
        .into_element()
}

/// The vertical level meter beside the transport (two 4px columns of 2px
/// segments; mock `.vmeter`, LevelMeter for the colours).
pub fn level_meter(left_on: usize, right_on: usize, total: usize) -> impl IntoElement {
    div()
        .flex()
        .gap(px(2.0))
        .child(column(left_on, total))
        .child(column(right_on, total))
        .into_element()
}

fn column(on: usize, total: usize) -> impl IntoElement {
    let mut col = div()
        .w(px(4.0))
        .flex()
        .flex_col()
        .flex_col_reverse()
        .gap(px(1.0));
    for i in 0..total {
        col = col.child(div().h(px(2.0)).w_full().bg(if i < on {
            rgb(theme::DARK.meter_low)
        } else {
            rgb(0x2A2A2A)
        }));
    }
    col
}

/// The vertical hairline meter in audio track headers (mock `.hm`).
pub fn header_meter(on: usize, total: usize) -> impl IntoElement {
    let mut col = div()
        .w(px(5.0))
        .flex()
        .flex_col()
        .flex_col_reverse()
        .gap(px(1.0));
    for i in 0..total {
        col = col.child(div().h(px(2.0)).w_full().rounded(px(1.0)).bg(if i < on {
            rgb(theme::DARK.meter_low)
        } else {
            rgb(0x262626)
        }));
    }
    col
}

/// The search field at the top of the library (mock `.search`).
pub fn search_field(text: &str) -> impl IntoElement {
    div()
        .h(px(30.0))
        .rounded(px(8.0))
        .bg(rgb(theme::DARK.field))
        .border_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .text_size(px(12.0))
        .text_color(rgb(theme::DARK.text_faint))
        .child(crate::icons::icon(
            Icon::Search,
            12.0,
            rgb(theme::DARK.text_faint),
        ))
        .child(SharedString::from(text.to_string()))
}

/// Helper: a canvas whose paint closure has window access, sized by the
/// parent (the caller styles the returned element).
pub fn canvas_of(
    paint: impl 'static + FnOnce(gpui::Bounds<Pixels>, &mut Window, &mut App),
) -> gpui::Canvas<()> {
    gpui::canvas(|_b, _w, _c| (), move |b, (), w, cx| paint(b, w, cx))
}

//! The Inspector (the real screenshot): the clip's name header, then the
//! collapsible VIDEO FADE / AUDIO FADE sections (fade rows with seconds
//! boxes and curve dropdowns) and GRADE (three wheels plus the five slider
//! rows), the last sections of InspectorView.swift at the screenshot's
//! layout.

use gpui::{SharedString, div, prelude::*, px};

use crate::icons::Icon;
use crate::theme;
use crate::view_model::{ClipKind, InspectorState};
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// The whole panel: 320 wide, panel background. The 1pt hairline between
/// the viewer and the inspector is drawn by the root layout (ContentView
/// puts one `Hairline(vertical: true)` there), so the panel itself has no
/// border (a border here would double the line).
pub fn inspector_panel(state: &InspectorState, empty: bool) -> gpui::Div {
    let empty = empty || state.selection_empty;
    let mut panel = div()
        .w(px(theme::INSPECTOR_WIDTH))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme::DARK.panel))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header(state, empty));
    if empty {
        panel = panel.child(
            div()
                .flex_1()
                .px(px(16.0))
                .pt(px(8.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::DARK.text_faint))
                .child("Nothing selected"),
        );
    } else {
        panel = panel.child(
            div()
                .overflow_hidden()
                .flex_1()
                .px(px(14.0))
                .pt(px(6.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(section("VIDEO FADE", true))
                .child(fade_row(
                    Icon::FadeIn,
                    "Fade In",
                    state.fade_in,
                    false,
                    true,
                ))
                .child(fade_row(
                    Icon::FadeOut,
                    "Fade Out",
                    state.fade_out,
                    false,
                    false,
                ))
                .child(section("AUDIO FADE", true))
                .child(fade_row(
                    Icon::FadeIn,
                    "Fade In",
                    state.audio_fade_in,
                    true,
                    true,
                ))
                .child(fade_row(
                    Icon::FadeOut,
                    "Fade Out",
                    state.audio_fade_out,
                    false,
                    false,
                ))
                .child(section("GRADE", true))
                .child(grade_wheels(state))
                .child(widgets::grade_row(
                    Icon::Sun,
                    "Exposure",
                    &format_exposure(state.grade_exposure),
                    0.5,
                ))
                .child(widgets::grade_row(Icon::Contrast, "Contrast", "0", 0.5))
                .child(widgets::grade_row(Icon::Drop, "Saturate", "0", 0.5))
                .child(widgets::grade_row(Icon::Thermometer, "Temp", "0", 0.5))
                .child(widgets::grade_row(Icon::Brush, "Tint", "0", 0.5)),
        );
    }
    panel
}

/// The header: film glyph and the clip's name (the screenshot shows the
/// selected clip's name, no range on the right).
fn header(state: &InspectorState, empty: bool) -> gpui::Div {
    let name = if empty {
        "Sequence"
    } else {
        state.clip_name.as_str()
    };
    div()
        .h(px(theme::TOOLBAR_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(9.0))
        .pl(px(14.0))
        .pr(px(13.0))
        .child(
            div()
                .size(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::icons::icon(
                    header_glyph(state, empty),
                    15.0,
                    rgb(theme::DARK.text_dim),
                )),
        )
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::DARK.text))
                .truncate()
                .child(SharedString::from(name.to_string())),
        )
        .child(div().flex_1())
}

/// The header's glyph: film for footage and titles, the wave for sound
/// (InspectorView.headerSymbol, narrowed to the stub's clip kinds).
fn header_glyph(state: &InspectorState, empty: bool) -> Icon {
    if empty {
        Icon::Film
    } else {
        match state.header_kind {
            ClipKind::Audio => Icon::Repeat,
            ClipKind::Text => Icon::Text,
            ClipKind::Video => Icon::Film,
        }
    }
}

/// A section head: the chevron and the tracked caps label (InspectorSection's
/// title row, expanded). The top padding gives the gap the screenshot has
/// before each section.
fn section(title: &'static str, _expanded: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(16.0))
        .pt(px(14.0))
        .child(crate::icons::icon(
            Icon::ChevronDown,
            9.0,
            rgb(theme::DARK.text_faint),
        ))
        .child(widgets::section_label(title, rgb(theme::DARK.text_dim)))
}

/// A fade row's needle: the seconds over the 2s span the box shows.
fn fade_needle(seconds: f32) -> f32 {
    (seconds / 2.0).clamp(0.02, 1.0)
}

fn fade_row(
    icon: Icon,
    label: &'static str,
    seconds: f32,
    accent_curve: bool,
    rising: bool,
) -> impl IntoElement {
    // The curve reads as accent only when the fade it edits is actually set.
    widgets::fade_row(
        icon,
        label,
        seconds,
        fade_needle(seconds),
        accent_curve && seconds > 0.0,
        rising,
    )
}

/// The three grade wheels with their labels (Shadows / Midtones /
/// Highlights), spread across the panel.
fn grade_wheels(state: &InspectorState) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .px(px(2.0))
        .child(wheel("Shadows", state.wheel_shadows))
        .child(wheel("Midtones", state.wheel_mid))
        .child(wheel("Highlights", state.wheel_highlights))
}

fn wheel(label: &'static str, knob: (f32, f32)) -> impl IntoElement {
    div()
        .w(px(84.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .child(widgets::color_wheel(knob))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(theme::DARK.text_dim))
                .child(label),
        )
}

/// "+0.00" with a real plus/minus, like the screenshot's readouts.
fn format_exposure(v: f32) -> String {
    let s = format!("{v:.2}");
    if v < 0.0 {
        format!("-{}", s.trim_start_matches('-'))
    } else {
        format!("+{s}")
    }
}

//! The Inspector: the picked clip's header and its PLAYBACK / TRANSFORM /
//! COLOR / TRANSITIONS / FADE sections at the mock's sizes (InspectorView
//! structure; the sequence's FRAME section shows for an empty project).

use gpui::{SharedString, div, prelude::*, px};

use crate::icons::Icon;
use crate::theme;
use crate::view_model::InspectorState;
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// The whole panel: 320 wide, hairline on its left.
pub fn inspector_panel(state: &InspectorState, empty: bool) -> gpui::Div {
    div()
        .w(px(theme::INSPECTOR_WIDTH))
        .flex_none()
        .h_full()
        .bg(rgb(theme::DARK.panel))
        .border_l_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header(state, empty))
        .child(div().overflow_hidden().flex_1().child(if empty {
            sequence_sections()
        } else {
            clip_sections(state)
        }))
}

/// The 44px head: film glyph, the clip's name, "V1 · 0:06–0:18" at the right.
fn header(state: &InspectorState, empty: bool) -> gpui::Div {
    let name = if empty {
        "Sequence"
    } else {
        state.clip_name.as_str()
    };
    div()
        .h(px(theme::TOOLBAR_HEIGHT))
        .flex()
        .items_center()
        .gap(px(9.0))
        .pl(px(16.0))
        .pr(px(13.0))
        .flex_none()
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
        .when(!empty, |d| {
            d.child(
                div()
                    .text_size(px(10.0))
                    .font_family(theme::MONO)
                    .text_color(rgb(theme::DARK.text_faint))
                    .child(SharedString::from(format!(
                        "{} · {}–{}",
                        state.track_label,
                        crate::timeline::geometry::short_time(state.range_start),
                        crate::timeline::geometry::short_time(state.range_end)
                    ))),
            )
        })
}

/// The header's glyph: film for footage and titles, the wave for sound
/// (InspectorView.headerSymbol, narrowed to the stub's clip kinds).
fn header_glyph(state: &InspectorState, empty: bool) -> Icon {
    if empty {
        Icon::Film
    } else {
        match state.header_kind {
            crate::view_model::ClipKind::Audio => Icon::Repeat,
            crate::view_model::ClipKind::Text => Icon::Text,
            crate::view_model::ClipKind::Video => Icon::Film,
        }
    }
}

/// Section wrapper: hairline above, caps title row, content (InspectorSection
/// minus the folding, which lands with the interactions).
fn section(title: &'static str, reset: bool, marked: bool) -> gpui::Div {
    let mut head = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(16.0))
        .child(widgets::section_label(title, rgb(theme::DARK.text_faint)));
    if marked {
        head = head.child(
            div()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(theme::DARK.accent)),
        );
    }
    if reset {
        // Reset sits at the row's right edge (mock: `.sec .h .reset`).
        head = head.child(div().flex_1()).child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme::DARK.text_dim))
                .child("Reset"),
        );
    } else {
        head = head.child(div().flex_1());
    }
    div()
        .border_t_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .pt(px(14.0))
        .pb(px(6.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(head)
}

/// PLAYBACK: the two big readouts and the ticked ruler with its red needle
/// (mock: readouts 22px mono, ruler 26px ticks + 2px accent needle).
fn playback_section(state: &InspectorState) -> gpui::Div {
    section("PLAYBACK", false, false)
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap(px(18.0))
                .child(widgets::readout(
                    &format!("{}", state.speed_percent),
                    "%",
                    "SPEED",
                ))
                .child(widgets::readout(
                    &format_gain(state.gain_db),
                    "dB",
                    "VOLUME",
                )),
        )
        .child(tick_ruler(state.speed_needle))
}

/// The tick band under the readouts (mock `.ruler`): fine vertical ticks and
/// the accent needle, drawn on a canvas.
fn tick_ruler(needle: f32) -> impl IntoElement {
    widgets::canvas_of(move |bounds, window, _cx| {
        let h = f32::from(bounds.size.height);
        // Ticks every 7px, 1px wide, faint.
        let mut x = bounds.left();
        while x < bounds.right() {
            widgets::paint_line(
                window,
                gpui::point(x, bounds.top()),
                gpui::point(x, bounds.top() + px(h)),
                1.0,
                rgb(0x3A3A3A),
            );
            x += px(7.0);
        }
        // The needle, slightly taller than the band.
        let nx = bounds.left() + (bounds.size.width * needle.clamp(0.0, 1.0));
        widgets::paint_line(
            window,
            gpui::point(nx, bounds.top() - px(2.0)),
            gpui::point(nx, bounds.top() + px(h + 2.0)),
            2.0,
            rgb(theme::DARK.accent),
        );
    })
    .h(px(26.0))
    .w_full()
}

/// TRANSFORM: three slider rows and Reset.
fn transform_section(state: &InspectorState) -> gpui::Div {
    section("TRANSFORM", true, false)
        .child(widgets::slider_row(
            "Scale",
            &format!("{}%", state.scale),
            0.48,
        ))
        .child(widgets::slider_row("X", &state.x.to_string(), 0.5))
        .child(widgets::slider_row("Y", &state.y.to_string(), 0.44))
}

/// COLOR: the three wheels with their caps labels and Reset.
fn color_section(state: &InspectorState) -> gpui::Div {
    section("COLOR", true, false).child(
        div()
            .flex()
            .justify_between()
            .child(wheel("SHADOWS", state.wheel_shadows))
            .child(wheel("MID", state.wheel_mid))
            .child(wheel("HIGHLIGHTS", state.wheel_highlights)),
    )
}

fn wheel(label: &'static str, knob: (f32, f32)) -> impl IntoElement {
    div()
        .w(px(80.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(7.0))
        .child(widgets::color_wheel(knob))
        .child(widgets::section_label(label, rgb(theme::DARK.text_faint)))
}

/// TRANSITIONS: a fold row with the accent dot (mock `.fold` + `.dot`).
fn transitions_row(marked: bool) -> impl IntoElement {
    div()
        .h(px(34.0))
        .border_t_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(widgets::section_label(
            "TRANSITIONS",
            rgb(theme::DARK.text_faint),
        ))
        .child(div().flex_1())
        .when(marked, |d| {
            d.child(
                div()
                    .size(px(5.0))
                    .rounded_full()
                    .bg(rgb(theme::DARK.accent)),
            )
        })
}

/// FADE: a fold row.
fn fade_row() -> impl IntoElement {
    div()
        .h(px(34.0))
        .border_t_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .flex()
        .items_center()
        .child(widgets::section_label("FADE", rgb(theme::DARK.text_faint)))
}

fn clip_sections(state: &InspectorState) -> gpui::Div {
    div()
        .px(px(18.0))
        .pt(px(4.0))
        .flex()
        .flex_col()
        .child(playback_section(state))
        .child(transform_section(state))
        .child(color_section(state))
        .child(transitions_row(state.has_transition_dot))
        .child(fade_row())
}

/// An empty project shows the sequence's FRAME and FRAME RATE instead
/// (first-launch-mock: pickers in raised fields).
fn sequence_sections() -> gpui::Div {
    div()
        .px(px(18.0))
        .pt(px(4.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(section("FRAME", false, false).child(sequence_pick_row("1920 × 1080")))
        .child(field_pair("1920", "1080"))
        .child(section("FRAME RATE", false, false).child(sequence_pick_row("30 fps")))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme::DARK.text_faint))
                .child("Matches the first video you import."),
        )
}

fn sequence_pick_row(text: &str) -> impl IntoElement {
    div()
        .h(px(30.0))
        .rounded(px(8.0))
        .bg(rgb(theme::DARK.field))
        .border_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .flex()
        .items_center()
        .px(px(10.0))
        .text_size(px(12.0))
        .text_color(rgb(theme::DARK.text_dim))
        .child(SharedString::from(text.to_string()))
}

fn field_pair(a: &str, b: &str) -> impl IntoElement {
    div()
        .grid()
        .grid_cols(2)
        .gap(px(8.0))
        .mt(px(-4.0))
        .child(sequence_pick_row(a))
        .child(sequence_pick_row(b))
}

/// "−3.0" with a real minus sign, like the mock's readouts.
fn format_gain(db: f32) -> String {
    let s = format!("{db:.1}");
    if db < 0.0 {
        format!("−{}", s.trim_start_matches('-'))
    } else {
        s
    }
}

//! The Inspector panel (the real screenshot's column, InspectorView.swift):
//!
//! - with `InspectorState::detail == None` (the demo backend) it draws the
//!   static P1 readouts (VIDEO FADE / AUDIO FADE / GRADE) unchanged;
//! - with a real selection (`detail == Some`) it draws the interactive
//!   inspector over the selected clip's model: fades and curves, colour
//!   grade (wheels, sliders, looks, LUT path, eye, reset, copy/paste), the
//!   incoming transition, speed and ramp, read-only text style / geometry
//!   (no public Editor setter yet — the note says so) and the audio
//!   controls (gain, EQ presets, track mute/solo, measured level meter).
//!
//! Every edit goes through `Backend::inspector_apply` → one `Editor` call
//! (one undo step). Sliders and colour wheels are drag-handled by
//! `Workspace` (bounds are recorded by the paint pass and stored in
//! `UiState::slider_bounds` / `wheel_bounds`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, Context, MouseButton, MouseDownEvent, Pixels, SharedString, div, prelude::*, px,
};

use editroom_project::{EqualizerPreset, FadeCurve};

use crate::actions::{FadeTarget, GradeField, InspectorAction, SliderAction, WheelKind};
use crate::content::{UiAction, Workspace, action_listener};
use crate::icons::Icon;
use crate::state::{TextFocus, UiState};
use crate::theme;
use crate::view_model::{
    ClipKind, FadeEditView, InspectorDetail, InspectorState, TransitionDetail,
};
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

pub const GRADE_LOOKS: [&str; 8] = [
    "Warm film",
    "Golden hour",
    "Film print",
    "Teal and orange",
    "Pastel",
    "Bleach bypass",
    "Mono",
    "Cool night",
];

const WIPE_DIRECTIONS: [&str; 4] = ["leftToRight", "rightToLeft", "topToBottom", "bottomToTop"];

const CURVES: [FadeCurve; 4] = [
    FadeCurve::Linear,
    FadeCurve::EaseIn,
    FadeCurve::EaseOut,
    FadeCurve::Smooth,
];

fn curve_from_key(key: &str) -> FadeCurve {
    match key {
        "easeIn" => FadeCurve::EaseIn,
        "easeOut" => FadeCurve::EaseOut,
        "smooth" => FadeCurve::Smooth,
        _ => FadeCurve::Linear,
    }
}

fn next_curve(key: &str) -> FadeCurve {
    let cur = curve_from_key(key);
    let idx = CURVES.iter().position(|c| *c == cur).unwrap_or(0);
    CURVES[(idx + 1) % CURVES.len()]
}

fn curve_label(c: FadeCurve) -> &'static str {
    match c {
        FadeCurve::Linear => "Linear",
        FadeCurve::EaseIn => "Exponential",
        FadeCurve::EaseOut => "Logarithmic",
        FadeCurve::Smooth => "S-Curve",
    }
}

/// How a slider's 0…1 position maps to an action (shared with the E2E
/// script driver's value setters).
pub fn slider_action_value(action: SliderAction, ratio: f64) -> InspectorAction {
    let ratio = ratio.clamp(0.0, 1.0);
    match action {
        SliderAction::Grade(field) => {
            let (lo, hi) = field.range();
            InspectorAction::Grade {
                field,
                value: lo + ratio * (hi - lo),
            }
        }
        SliderAction::TransitionDuration(clip) => InspectorAction::SetTransitionDuration {
            clip,
            duration: 0.1 + ratio * 2.9,
        },
        SliderAction::TransitionSoftness(clip) => InspectorAction::SetTransitionSoftness {
            clip,
            softness: ratio * 0.95,
        },
        SliderAction::Speed => InspectorAction::SetSpeed(0.25 * 16.0_f64.powf(ratio)),
        SliderAction::RampStartSpeed => InspectorAction::SetRamp {
            on: true,
            start_speed: Some(0.25 * 16.0_f64.powf(ratio)),
            end_speed: None,
        },
        SliderAction::RampEndSpeed => InspectorAction::SetRamp {
            on: true,
            start_speed: None,
            end_speed: Some(0.25 * 16.0_f64.powf(ratio)),
        },
        SliderAction::FadeIn(target) => InspectorAction::SetFade {
            target,
            fade_in: Some(ratio * 2.0),
            fade_out: None,
            in_curve: None,
            out_curve: None,
        },
        SliderAction::FadeOut(target) => InspectorAction::SetFade {
            target,
            fade_in: None,
            fade_out: Some(ratio * 2.0),
            in_curve: None,
            out_curve: None,
        },
        SliderAction::Gain => InspectorAction::SetGain(-24.0 + ratio * 36.0),
        SliderAction::TextSize => InspectorAction::SetTextSize(
            TEXT_SIZE_SLIDER.0 + ratio * (TEXT_SIZE_SLIDER.1 - TEXT_SIZE_SLIDER.0),
        ),
        SliderAction::TextX => InspectorAction::SetTextPosition {
            x: Some(-1.0 + ratio * 3.0),
            y: None,
        },
        SliderAction::TextY => InspectorAction::SetTextPosition {
            x: None,
            y: Some(-1.0 + ratio * 3.0),
        },
        SliderAction::TextTracking => {
            let value = -50.0 + ratio * 150.0;
            InspectorAction::SetTextTracking((value.abs() >= 0.05).then_some(value))
        }
        SliderAction::TransformScale => InspectorAction::SetTransformScale(0.05 + ratio * 9.95),
        SliderAction::TransformX => InspectorAction::SetTransformOffset {
            x: Some(-1.0 + ratio * 2.0),
            y: None,
        },
        SliderAction::TransformY => InspectorAction::SetTransformOffset {
            x: None,
            y: Some(-1.0 + ratio * 2.0),
        },
        SliderAction::TransformRotation => {
            InspectorAction::SetTransformRotation(-180.0 + ratio * 360.0)
        }
        SliderAction::Opacity => InspectorAction::SetOpacity(ratio * 100.0),
    }
}

/// The slider's 0…1 position for the current model value.
fn slider_ratio(action: SliderAction, detail: &InspectorDetail) -> f64 {
    match action {
        SliderAction::Grade(field) => {
            let (lo, hi) = field.range();
            let value = match field {
                GradeField::Exposure => detail.grade.exposure,
                GradeField::Contrast => detail.grade.contrast,
                GradeField::Saturation => detail.grade.saturation,
                GradeField::Temperature => detail.grade.temperature,
                GradeField::Tint => detail.grade.tint,
                GradeField::ShadowsLevel => detail.grade.shadows_level,
                GradeField::MidtonesLevel => detail.grade.midtones_level,
                GradeField::HighlightsLevel => detail.grade.highlights_level,
                GradeField::LookIntensity => detail.grade.look_intensity,
            };
            ((value - lo) / (hi - lo)).clamp(0.0, 1.0)
        }
        SliderAction::TransitionDuration(_) => detail
            .transition
            .as_ref()
            .map(|t| ((t.duration - 0.1) / 2.9).clamp(0.0, 1.0))
            .unwrap_or(0.14),
        SliderAction::TransitionSoftness(_) => detail
            .transition
            .as_ref()
            .map(|t| (t.softness.unwrap_or(0.0) / 0.95).clamp(0.0, 1.0))
            .unwrap_or(0.0),
        SliderAction::Speed => ((detail.speed / 0.25).ln() / 16.0_f64.ln()).clamp(0.0, 1.0),
        SliderAction::RampStartSpeed => detail
            .ramp
            .as_ref()
            .map(|r| ((r.start_speed / 0.25).ln() / 16.0_f64.ln()).clamp(0.0, 1.0))
            .unwrap_or(0.0),
        SliderAction::RampEndSpeed => detail
            .ramp
            .as_ref()
            .map(|r| ((r.end_speed / 0.25).ln() / 16.0_f64.ln()).clamp(0.0, 1.0))
            .unwrap_or(1.0),
        SliderAction::FadeIn(target) => {
            let fade = match target {
                FadeTarget::Video => detail.video_fade.as_ref(),
                FadeTarget::Audio => detail.audio_fade.as_ref(),
            };
            fade.map(|f| (f.fade_in / 2.0).clamp(0.0, 1.0))
                .unwrap_or(0.0)
        }
        SliderAction::FadeOut(target) => {
            let fade = match target {
                FadeTarget::Video => detail.video_fade.as_ref(),
                FadeTarget::Audio => detail.audio_fade.as_ref(),
            };
            fade.map(|f| (f.fade_out / 2.0).clamp(0.0, 1.0))
                .unwrap_or(0.0)
        }
        SliderAction::Gain => ((detail.gain_db + 24.0) / 36.0).clamp(0.0, 1.0),
        SliderAction::TextSize => detail
            .text
            .as_ref()
            .map(|t| {
                ((t.size - TEXT_SIZE_SLIDER.0) / (TEXT_SIZE_SLIDER.1 - TEXT_SIZE_SLIDER.0))
                    .clamp(0.0, 1.0)
            })
            .unwrap_or(TEXT_SIZE_DEFAULT_RATIO),
        SliderAction::TextX => detail
            .text
            .as_ref()
            .map(|t| ((t.x + 1.0) / 3.0).clamp(0.0, 1.0))
            .unwrap_or(0.5),
        SliderAction::TextY => detail
            .text
            .as_ref()
            .map(|t| ((t.y + 1.0) / 3.0).clamp(0.0, 1.0))
            .unwrap_or(0.5),
        SliderAction::TextTracking => detail
            .text
            .as_ref()
            .map(|t| ((t.tracking.unwrap_or(0.0) + 50.0) / 150.0).clamp(0.0, 1.0))
            .unwrap_or(1.0 / 3.0),
        SliderAction::TransformScale => detail
            .transform
            .as_ref()
            .map(|t| ((t.scale - 0.05) / 9.95).clamp(0.0, 1.0))
            .unwrap_or(0.095),
        SliderAction::TransformX => detail
            .transform
            .as_ref()
            .map(|t| ((t.x + 1.0) / 2.0).clamp(0.0, 1.0))
            .unwrap_or(0.5),
        SliderAction::TransformY => detail
            .transform
            .as_ref()
            .map(|t| ((t.y + 1.0) / 2.0).clamp(0.0, 1.0))
            .unwrap_or(0.5),
        SliderAction::TransformRotation => detail
            .transform
            .as_ref()
            .map(|t| ((t.rotation + 180.0) / 360.0).clamp(0.0, 1.0))
            .unwrap_or(0.5),
        SliderAction::Opacity => detail
            .transform
            .as_ref()
            .map(|t| t.opacity.clamp(0.0, 1.0))
            .unwrap_or(1.0),
    }
}

fn slider_value_text(action: SliderAction, ratio: f64, detail: &InspectorDetail) -> String {
    let ratio = ratio.clamp(0.0, 1.0);
    match action {
        SliderAction::Grade(field) => {
            let (lo, hi) = field.range();
            let value = lo + ratio * (hi - lo);
            match field {
                GradeField::Exposure => format!("{value:+.2}"),
                GradeField::LookIntensity => format!("{:.0}%", value * 100.0),
                _ => format!("{value:+.0}"),
            }
        }
        SliderAction::TransitionDuration(_) => format!("{:.2}s", 0.1 + ratio * 2.9),
        SliderAction::TransitionSoftness(_) => format!("{:.0}%", ratio * 95.0),
        SliderAction::Speed => format!("{:.2}×", 0.25 * 16.0_f64.powf(ratio)),
        SliderAction::RampStartSpeed => format!("{:.2}×", 0.25 * 16.0_f64.powf(ratio)),
        SliderAction::RampEndSpeed => format!("{:.2}×", 0.25 * 16.0_f64.powf(ratio)),
        SliderAction::FadeIn(target) | SliderAction::FadeOut(target) => {
            let _ = (target, detail);
            format!("{:.2}s", ratio * 2.0)
        }
        SliderAction::Gain => format!("{:+.1} dB", -24.0 + ratio * 36.0),
        SliderAction::TextSize => format!(
            "{:.0}",
            TEXT_SIZE_SLIDER.0 + ratio * (TEXT_SIZE_SLIDER.1 - TEXT_SIZE_SLIDER.0)
        ),
        SliderAction::TextX | SliderAction::TextY => {
            let _ = detail;
            format!("{:+.2}", -1.0 + ratio * 3.0)
        }
        SliderAction::TextTracking => format!("{:+.1}%", -50.0 + ratio * 150.0),
        SliderAction::TransformScale => format!("{:.0}%", (0.05 + ratio * 9.95) * 100.0),
        SliderAction::TransformX | SliderAction::TransformY => {
            format!("{:+.3}", -1.0 + ratio * 2.0)
        }
        SliderAction::TransformRotation => format!("{:+.0}°", -180.0 + ratio * 360.0),
        SliderAction::Opacity => format!("{:.0}%", ratio * 100.0),
    }
}

/// The title size slider's range in points: the editor's own
/// `TEXT_SIZE_RANGE` (1…4096), so every size the editor accepts is reachable
/// on the slider and the action, ratio and value text can never disagree
/// with `Editor::set_text_style`'s bounds. (The original inspector's row runs
/// 12…600, but its model accepts any size a project holds.)
pub const TEXT_SIZE_SLIDER: (f64, f64) = editroom_editor::document::TEXT_SIZE_RANGE;

/// The default title size's position on the size slider (the default text
/// style is 110 pt; see `editroom_project::TextStyle`).
pub const TEXT_SIZE_DEFAULT_RATIO: f64 =
    (110.0 - TEXT_SIZE_SLIDER.0) / (TEXT_SIZE_SLIDER.1 - TEXT_SIZE_SLIDER.0);

/// `#RRGGBB` for a text colour (alpha shown separately when not opaque).
pub(crate) fn color_to_hex(color: (f64, f64, f64, f64)) -> String {
    let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(color.0),
        channel(color.1),
        channel(color.2)
    )
}

/// Parses `#RRGGBB` or `#RRGGBBAA` (the `#` optional) into 0…1 RGBA.
pub(crate) fn parse_hex_color(text: &str) -> Option<(f64, f64, f64, f64)> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| -> Option<f64> {
        u8::from_str_radix(&hex[i..i + 2], 16)
            .ok()
            .map(|v| f64::from(v) / 255.0)
    };
    let a = if hex.len() == 8 { byte(6)? } else { 1.0 };
    Some((byte(0)?, byte(2)?, byte(4)?, a))
}

// ---- the panel -------------------------------------------------------------

/// The whole panel: 320 wide, panel background. The demo backend (no
/// `detail`) keeps the exact P1 readouts; the editor backend draws the
/// interactive inspector.
pub fn inspector_panel(
    state: &InspectorState,
    empty: bool,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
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
    } else if let Some(detail) = &state.detail {
        panel = panel.child(interactive_body(detail, ui, cx));
    } else {
        panel = panel.child(static_body(state));
    }
    panel
}

/// The P1 static readouts (demo backend): unchanged so the alignment
/// screenshots stay identical.
fn static_body(state: &InspectorState) -> gpui::Div {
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
        .child(widgets::grade_row(Icon::Brush, "Tint", "0", 0.5))
}

/// The interactive inspector for a real selection.
fn interactive_body(
    d: &InspectorDetail,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .px(px(14.0))
        .pt(px(4.0))
        .pb(px(18.0));

    // VIDEO FADE
    if let Some(fade) = &d.video_fade {
        body = body
            .child(section("VIDEO FADE", true))
            .child(fade_slider_row(
                Icon::FadeIn,
                "Fade In",
                "fade-video-in",
                SliderAction::FadeIn(FadeTarget::Video),
                fade,
                true,
                ui,
                cx,
            ))
            .child(fade_slider_row(
                Icon::FadeOut,
                "Fade Out",
                "fade-video-out",
                SliderAction::FadeOut(FadeTarget::Video),
                fade,
                false,
                ui,
                cx,
            ));
    }
    // AUDIO FADE
    if let Some(fade) = &d.audio_fade {
        body = body
            .child(section("AUDIO FADE", true))
            .child(fade_slider_row(
                Icon::FadeIn,
                "Fade In",
                "fade-audio-in",
                SliderAction::FadeIn(FadeTarget::Audio),
                fade,
                true,
                ui,
                cx,
            ))
            .child(fade_slider_row(
                Icon::FadeOut,
                "Fade Out",
                "fade-audio-out",
                SliderAction::FadeOut(FadeTarget::Audio),
                fade,
                false,
                ui,
                cx,
            ));
    }

    // GRADE
    body = body.child(section("GRADE", true));
    if d.grade.can_grade {
        body = body.child(grade_wheels_interactive(d, ui, cx));
        body = body
            .child(cycle_row(
                "Look",
                &d.grade.look.clone().unwrap_or_else(|| "None".into()),
                look_action(&d.grade.look, 1),
                Some(look_action(&d.grade.look, -1)),
                cx,
            ))
            .child(slider_row(
                Icon::Sun,
                "Exposure",
                "grade-exposure",
                SliderAction::Grade(GradeField::Exposure),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Contrast,
                "Contrast",
                "grade-contrast",
                SliderAction::Grade(GradeField::Contrast),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Drop,
                "Saturate",
                "grade-saturation",
                SliderAction::Grade(GradeField::Saturation),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Thermometer,
                "Temp",
                "grade-temp",
                SliderAction::Grade(GradeField::Temperature),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Brush,
                "Tint",
                "grade-tint",
                SliderAction::Grade(GradeField::Tint),
                d,
                ui,
                cx,
            ))
            .child(level_slider_row(
                "Shadows",
                "grade-shadows-level",
                GradeField::ShadowsLevel,
                d,
                ui,
                cx,
            ))
            .child(level_slider_row(
                "Midtones",
                "grade-midtones-level",
                GradeField::MidtonesLevel,
                d,
                ui,
                cx,
            ))
            .child(level_slider_row(
                "Highlights",
                "grade-highlights-level",
                GradeField::HighlightsLevel,
                d,
                ui,
                cx,
            ));
        if d.grade.look.is_some() {
            body = body.child(slider_row_with(
                "Look amt",
                "grade-look-intensity",
                SliderAction::Grade(GradeField::LookIntensity),
                d,
                ui,
                cx,
            ));
        }
        // LUT path field + apply (validated through editroom_render::CubeLut).
        let lut_focused = ui.text_focus == TextFocus::LutPath;
        let lut_field_value = if lut_focused || !ui.lut_path.is_empty() {
            ui.lut_path.clone()
        } else {
            d.grade
                .look
                .clone()
                .filter(|l| crate::actions::look_is_lut(l))
                .unwrap_or_default()
        };
        let lut_shown = if lut_focused {
            format!("{}|", ui.lut_path)
        } else if lut_field_value.is_empty() {
            "LUT path (.cube)".into()
        } else {
            lut_field_value.clone()
        };
        body = body.child(
            div()
                .flex()
                .gap(px(6.0))
                .items_center()
                .child(
                    div()
                        .id("lut-field")
                        .flex_1()
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme::DARK.field))
                        .border_1()
                        .border_color(if lut_focused {
                            rgb(theme::DARK.accent)
                        } else {
                            theme::ink(theme::DARK.stroke_alpha)
                        })
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(rgb(theme::DARK.text_dim))
                        .truncate()
                        .child(SharedString::from(lut_shown))
                        .on_click(action_listener(cx, UiAction::Focus(TextFocus::LutPath))),
                )
                .child(
                    small_button("Apply", "lut-apply", false, cx).on_click(action_listener(
                        cx,
                        UiAction::Inspector(InspectorAction::SetLut {
                            path: Some(lut_field_value.clone()),
                        }),
                    )),
                )
                .child(
                    small_button("Clear", "lut-clear", false, cx).on_click(action_listener(
                        cx,
                        UiAction::Inspector(InspectorAction::SetLut { path: None }),
                    )),
                ),
        );
        if let Some(error) = &ui.lut_error {
            body = body.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme::ALERT))
                    .child(SharedString::from(format!("LUT error: {error}"))),
            );
        }
        if let Some(lut) = &d.lut {
            let message = if lut.ok {
                format!("LUT loaded: {}", lut.summary)
            } else {
                format!("LUT error: {}", lut.summary)
            };
            body = body.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(if lut.ok {
                        theme::DARK.text_dim
                    } else {
                        theme::ALERT
                    }))
                    .child(SharedString::from(message)),
            );
        }
        // Grade buttons: eye, reset, copy/paste grade.
        body =
            body.child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        small_button(
                            if d.grade.off { "Grade Off" } else { "Grade On" },
                            "grade-eye",
                            d.grade.off,
                            cx,
                        )
                        .on_click(action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::GradeOff(!d.grade.off)),
                        )),
                    )
                    .child(small_button("Reset", "grade-reset", false, cx).on_click(
                        action_listener(cx, UiAction::Inspector(InspectorAction::ResetGrade)),
                    ))
                    .child(
                        small_button("Copy Grade", "grade-copy", false, cx).on_click(
                            action_listener(cx, UiAction::Inspector(InspectorAction::CopyGrade)),
                        ),
                    )
                    .child(
                        small_button("Paste Grade", "grade-paste", false, cx).on_click(
                            action_listener(cx, UiAction::Inspector(InspectorAction::PasteGrade)),
                        ),
                    ),
            );
    } else {
        body = body.child(read_only_line("Select a video or image clip to grade"));
    }

    // TRANSITION
    if let Some(tr) = &d.transition {
        body = body
            .child(section("TRANSITION", true))
            .child(transition_rows(tr, cx))
            .child(slider_row(
                Icon::Curve,
                "Duration",
                "transition-duration",
                SliderAction::TransitionDuration(tr.clip_id),
                d,
                ui,
                cx,
            ));
        if tr.kind == "wipe" {
            body = body
                .child(cycle_row(
                    "Direction",
                    wipe_dir_label(tr.direction.as_deref().unwrap_or("leftToRight")),
                    UiAction::Inspector(InspectorAction::SetTransitionDirection {
                        clip: tr.clip_id,
                        direction: next_wipe_dir(tr.direction.as_deref().unwrap_or("leftToRight"))
                            .to_string(),
                    }),
                    None,
                    cx,
                ))
                .child(slider_row(
                    Icon::Curve,
                    "Softness",
                    "transition-softness",
                    SliderAction::TransitionSoftness(tr.clip_id),
                    d,
                    ui,
                    cx,
                ));
        }
        body = body.child(div().flex().gap(px(6.0)).child(
            small_button("Remove", "transition-remove", false, cx).on_click(action_listener(
                cx,
                UiAction::Inspector(InspectorAction::RemoveTransition { clip: tr.clip_id }),
            )),
        ));
    } else if d.can_add_dissolve {
        body =
            body.child(section("TRANSITION", true))
                .child(div().flex().gap(px(6.0)).child(
                    small_button("Add Dissolve", "add-dissolve", false, cx).on_click(
                        action_listener(cx, UiAction::Inspector(InspectorAction::AddDissolve)),
                    ),
                ));
    }

    // SPEED
    body = body.child(section("SPEED", true)).child(slider_row(
        Icon::Play,
        "Speed",
        "speed-value",
        SliderAction::Speed,
        d,
        ui,
        cx,
    ));
    if let Some(ramp) = &d.ramp {
        body = body
            .child(read_only_line(&format!(
                "Speed ramp {:.2}× → {:.2}× (footage {:.2}s–{:.2}s)",
                ramp.start_speed, ramp.end_speed, ramp.in_from, ramp.out_to
            )))
            .child(slider_row(
                Icon::Play,
                "Start",
                "ramp-start",
                SliderAction::RampStartSpeed,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                "End",
                "ramp-end",
                SliderAction::RampEndSpeed,
                d,
                ui,
                cx,
            ));
    } else {
        body = body.child(div().flex().gap(px(6.0)).child(
            small_button("Add Speed Ramp", "ramp-add", false, cx).on_click(action_listener(
                cx,
                UiAction::Inspector(InspectorAction::SetRamp {
                    on: true,
                    start_speed: Some(0.5),
                    end_speed: Some(2.0),
                }),
            )),
        ));
    }

    // TEXT (editable through the Editor's set_text_* setters)
    if let Some(text) = &d.text {
        let string_focused = ui.text_focus == TextFocus::TextString;
        let string_shown = if string_focused {
            format!("{}|", ui.text_string)
        } else {
            text.string.clone()
        };
        let font_focused = ui.text_focus == TextFocus::TextFont;
        let font_shown = if font_focused {
            format!("{}|", ui.text_font)
        } else if text.font_name.is_empty() {
            "system".to_string()
        } else {
            text.font_name.clone()
        };
        let color_focused = ui.text_focus == TextFocus::TextColor;
        let color_shown = if color_focused {
            format!("{}|", ui.text_color)
        } else {
            color_to_hex(text.color)
        };
        let color_swatch = {
            let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            (channel(text.color.0) << 16) | (channel(text.color.1) << 8) | channel(text.color.2)
        };
        body = body
            .child(section("TEXT", true))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(text_field_box(
                        "text-string-field",
                        string_shown,
                        string_focused,
                        TextFocus::TextString,
                        cx,
                    ))
                    .child(
                        small_button("Apply", "text-string-apply", false, cx).on_click(
                            action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextString(
                                    if string_focused {
                                        ui.text_string.clone()
                                    } else {
                                        text.string.clone()
                                    },
                                )),
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(text_field_box(
                        "text-font-field",
                        font_shown,
                        font_focused,
                        TextFocus::TextFont,
                        cx,
                    ))
                    .child(
                        small_button("Apply", "text-font-apply", false, cx).on_click(
                            action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextFont(
                                    if font_focused {
                                        ui.text_font.trim().to_string()
                                    } else {
                                        text.font_name.clone()
                                    },
                                )),
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        small_button("Regular", "text-regular", !text.bold, cx).on_click(
                            action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextBold(false)),
                            ),
                        ),
                    )
                    .child(small_button("Bold", "text-bold", text.bold, cx).on_click(
                        action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::SetTextBold(true)),
                        ),
                    )),
            )
            .child(slider_row(
                Icon::Play,
                "Size",
                "text-size",
                SliderAction::TextSize,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                "Track",
                "text-tracking",
                SliderAction::TextTracking,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                "Pos X",
                "text-x",
                SliderAction::TextX,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                "Pos Y",
                "text-y",
                SliderAction::TextY,
                d,
                ui,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        div()
                            .w(px(14.0))
                            .h(px(14.0))
                            .rounded(px(3.0))
                            .bg(rgb(color_swatch))
                            .border_1()
                            .border_color(theme::ink(theme::DARK.stroke_alpha)),
                    )
                    .child(text_field_box(
                        "text-color-field",
                        color_shown,
                        color_focused,
                        TextFocus::TextColor,
                        cx,
                    ))
                    .child(
                        small_button("Apply", "text-color-apply", false, cx).on_click(
                            action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextColorHex(
                                    if color_focused {
                                        ui.text_color.trim().to_string()
                                    } else {
                                        color_to_hex(text.color)
                                    },
                                )),
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        small_button("Outline", "text-outline", text.outline_on, cx).on_click(
                            action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextOutline(
                                    !text.outline_on,
                                )),
                            ),
                        ),
                    )
                    .child(
                        small_button("Shadow", "text-shadow", text.shadow_on, cx).on_click(
                            action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextShadow(
                                    !text.shadow_on,
                                )),
                            ),
                        ),
                    ),
            );
    }

    // GEOMETRY (editable: scale, position, rotation, opacity, blend mode)
    if let Some(tf) = &d.transform {
        body = body
            .child(section("GEOMETRY", true))
            .child(slider_row(
                Icon::Play,
                "Scale",
                "transform-scale",
                SliderAction::TransformScale,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                "Pos X",
                "transform-x",
                SliderAction::TransformX,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                "Pos Y",
                "transform-y",
                SliderAction::TransformY,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                "Rotate",
                "transform-rotation",
                SliderAction::TransformRotation,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Drop,
                "Opacity",
                "transform-opacity",
                SliderAction::Opacity,
                d,
                ui,
                cx,
            ))
            .child(blend_mode_row(tf, cx))
            .child(div().flex().gap(px(6.0)).child(
                small_button("Reset", "transform-reset", false, cx).on_click(action_listener(
                    cx,
                    UiAction::Inspector(InspectorAction::SetTransformReset),
                )),
            ));
    }

    // AUDIO
    if d.audio_fade.is_some() || d.track_is_audio {
        body = body.child(section("AUDIO", true));
        body = body
            .child(slider_row(
                Icon::Drop,
                "Gain",
                "audio-gain",
                SliderAction::Gain,
                d,
                ui,
                cx,
            ))
            .child(eq_row(d, cx));
        // Measured levels from the cached waveform (RMS envelope + peak).
        let (env_db, peak_db) = d
            .audio_levels
            .unwrap_or((f64::NEG_INFINITY, f64::NEG_INFINITY));
        if d.audio_levels.is_some() {
            let total = 8usize;
            let lit = |db: f64| -> usize {
                if !db.is_finite() {
                    return 0;
                }
                (((db.clamp(-60.0, 0.0) + 60.0) / 60.0) * total as f64).ceil() as usize
            };
            body = body
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(widgets::level_meter(lit(peak_db), lit(env_db), total))
                        .child(read_only_line(&format!(
                            "Peak {peak_db:.1} dB · RMS {env_db:.1} dB"
                        ))),
                )
                .child(read_only_line(
                    "Meter source: cached waveform peaks (RMS envelope + peak, dBFS); \
                     levels refresh after the waveform decodes",
                ));
        } else {
            body = body.child(read_only_line(
                "No waveform yet (level meter needs the cached waveform)",
            ));
        }
        // Track switches.
        body = body.child(
            div()
                .flex()
                .gap(px(6.0))
                .child(
                    small_button(
                        if d.track_muted { "Unmute" } else { "Mute" },
                        "track-mute",
                        d.track_muted,
                        cx,
                    )
                    .on_click(action_listener(
                        cx,
                        UiAction::Inspector(InspectorAction::TrackSwitch {
                            switch: crate::actions::TrackSwitchView::Muted,
                            on: !d.track_muted,
                            audio: true,
                        }),
                    )),
                )
                .child(
                    small_button(
                        if d.track_solo { "Unsolo" } else { "Solo" },
                        "track-solo",
                        d.track_solo,
                        cx,
                    )
                    .on_click(action_listener(
                        cx,
                        UiAction::Inspector(InspectorAction::TrackSwitch {
                            switch: crate::actions::TrackSwitchView::Solo,
                            on: !d.track_solo,
                            audio: true,
                        }),
                    )),
                )
                .child(
                    small_button(
                        if d.locked { "Unlock" } else { "Lock" },
                        "track-lock",
                        d.locked,
                        cx,
                    )
                    .on_click(action_listener(
                        cx,
                        UiAction::Inspector(InspectorAction::TrackSwitch {
                            switch: crate::actions::TrackSwitchView::Locked,
                            on: !d.locked,
                            audio: true,
                        }),
                    )),
                ),
        );
    }

    if let Some(note) = &d.note {
        body = body.child(
            div()
                .pt(px(4.0))
                .text_size(px(9.5))
                .text_color(rgb(theme::DARK.text_faint))
                .child(SharedString::from(note.clone())),
        );
    }
    div()
        .id("inspector-body")
        .flex_1()
        .overflow_hidden()
        .relative()
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _w, cx| {
            this.on_inspector_scroll(event, cx);
        }))
        .child(body.mt(px(-ui.inspector_scroll)))
}

/// The 18 blend modes in `BlendMode::key()` order (the inspector cycles
/// through them; the backend parses the key back to `BlendMode`).
pub(crate) const BLEND_KEYS: [&str; 18] = [
    "normal",
    "darken",
    "multiply",
    "color_burn",
    "linear_burn",
    "lighten",
    "screen",
    "color_dodge",
    "add",
    "overlay",
    "soft_light",
    "hard_light",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

fn blend_mode_row(
    tf: &crate::view_model::TransformDetail,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let current_key =
        editroom_project::BlendMode::from_key(&tf.blend_mode.to_lowercase().replace(' ', "_"))
            .map(|mode| mode.key())
            .unwrap_or_else(|| "normal".to_string());
    let index = BLEND_KEYS
        .iter()
        .position(|key| *key == current_key)
        .unwrap_or(0) as i32;
    let len = BLEND_KEYS.len() as i32;
    let step = |delta: i32| -> UiAction {
        let next = (index + delta).rem_euclid(len) as usize;
        UiAction::Inspector(InspectorAction::SetBlendMode(BLEND_KEYS[next].to_string()))
    };
    cycle_row("Blend", &tf.blend_mode, step(1), Some(step(-1)), cx)
}

fn text_field_box(
    id: &'static str,
    shown: String,
    focused: bool,
    focus: TextFocus,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .h(px(22.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .bg(rgb(theme::DARK.field))
        .border_1()
        .border_color(if focused {
            rgb(theme::DARK.accent)
        } else {
            theme::ink(theme::DARK.stroke_alpha)
        })
        .flex()
        .items_center()
        .text_size(px(10.5))
        .text_color(rgb(theme::DARK.text))
        .truncate()
        .child(SharedString::from(shown))
        .on_click(action_listener(cx, UiAction::Focus(focus)))
}

fn read_only_line(text: &str) -> gpui::Div {
    div()
        .text_size(px(10.5))
        .text_color(rgb(theme::DARK.text_dim))
        .child(SharedString::from(text.to_string()))
}

fn small_button(
    label: &'static str,
    id: &'static str,
    active: bool,
    _cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .bg(if active {
            rgb(theme::DARK.text)
        } else {
            rgb(theme::DARK.field)
        })
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            rgb(theme::DARK.on_text)
        } else {
            rgb(theme::DARK.text)
        })
        .flex()
        .items_center()
        .child(label)
}

fn section(title: &'static str, _expanded: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(16.0))
        .pt(px(12.0))
        .child(crate::icons::icon(
            Icon::ChevronDown,
            9.0,
            rgb(theme::DARK.text_faint),
        ))
        .child(widgets::section_label(title, rgb(theme::DARK.text_dim)))
}

fn level_slider_row(
    label: &'static str,
    id: &'static str,
    field: GradeField,
    d: &InspectorDetail,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    slider_row_with(label, id, SliderAction::Grade(field), d, ui, cx)
}

fn slider_row(
    icon: Icon,
    label: &'static str,
    id: &'static str,
    action: SliderAction,
    d: &InspectorDetail,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let _ = icon;
    slider_row_with(label, id, action, d, ui, cx)
}

fn slider_row_with(
    label: &'static str,
    id: &'static str,
    action: SliderAction,
    d: &InspectorDetail,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let model_ratio = slider_ratio(action, d);
    let draft = ui
        .slider_draft
        .as_ref()
        .filter(|(k, _)| k == id)
        .map(|(_, v)| *v);
    let ratio = draft.unwrap_or(model_ratio) as f32;
    let value_text = slider_value_text(action, ratio as f64, d);
    let bounds_map = ui.slider_bounds.clone();
    let track = div()
        .id(id)
        .flex_1()
        .h(px(22.0))
        .relative()
        .child(widgets::slider(ratio))
        .child(bounds_recorder(bounds_map, id))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(
                move |this: &mut Workspace, event: &MouseDownEvent, _w, cx| {
                    this.inspector_slider_down(id, action, f32::from(event.position.x), cx);
                },
            ),
        );
    div()
        .h(px(theme::FADE_ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .w(px(54.0))
                .text_size(px(11.0))
                .text_color(rgb(theme::DARK.text))
                .truncate()
                .child(label),
        )
        .child(track)
        .child(widgets::value_box(&value_text, 56.0))
}

fn bounds_recorder(
    map: Arc<Mutex<HashMap<&'static str, Bounds<Pixels>>>>,
    key: &'static str,
) -> impl IntoElement {
    widgets::canvas_of(move |bounds, _window, _cx| {
        if let Ok(mut guard) = map.lock() {
            guard.insert(key, bounds);
        }
    })
    .size_full()
    .absolute()
    .top_0()
    .left_0()
}

#[allow(clippy::too_many_arguments)]
fn fade_slider_row(
    icon: Icon,
    label: &'static str,
    id: &'static str,
    action: SliderAction,
    fade: &FadeEditView,
    rising: bool,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let target = match action {
        SliderAction::FadeIn(t) | SliderAction::FadeOut(t) => t,
        _ => FadeTarget::Video,
    };
    let detail_ratio = match action {
        SliderAction::FadeIn(_) => (fade.fade_in / 2.0).clamp(0.0, 1.0),
        _ => (fade.fade_out / 2.0).clamp(0.0, 1.0),
    };
    let draft = ui
        .slider_draft
        .as_ref()
        .filter(|(k, _)| k == id)
        .map(|(_, v)| *v);
    let ratio = (draft.unwrap_or(detail_ratio)) as f32;
    let seconds = ratio * 2.0;
    let curve_key_str = if rising {
        fade.in_curve.as_str()
    } else {
        fade.out_curve.as_str()
    };
    let next = next_curve(curve_key_str);
    let curve_action = if rising {
        InspectorAction::SetFade {
            target,
            fade_in: None,
            fade_out: None,
            in_curve: Some(next),
            out_curve: None,
        }
    } else {
        InspectorAction::SetFade {
            target,
            fade_in: None,
            fade_out: None,
            in_curve: None,
            out_curve: Some(next),
        }
    };
    let bounds_map = ui.slider_bounds.clone();
    let track = div()
        .id(id)
        .flex_1()
        .h(px(22.0))
        .relative()
        .child(widgets::slider(ratio))
        .child(bounds_recorder(bounds_map, id))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(
                move |this: &mut Workspace, event: &MouseDownEvent, _w, cx| {
                    this.inspector_slider_down(id, action, f32::from(event.position.x), cx);
                },
            ),
        );
    div()
        .h(px(theme::FADE_ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(crate::icons::icon(icon, 13.0, rgb(theme::DARK.text_dim)))
        .child(
            div()
                .w(px(46.0))
                .text_size(px(11.0))
                .text_color(rgb(theme::DARK.text))
                .child(label),
        )
        .child(track)
        .child(widgets::value_box(
            &format!("{seconds:.2}s"),
            theme::VALUE_BOX_WIDTH,
        ))
        .child(
            div()
                .id(SharedString::from(format!("{id}-curve")))
                .on_click(action_listener(cx, UiAction::Inspector(curve_action)))
                .child(widgets::curve_box(seconds > 0.0, rising)),
        )
}

fn level_slider_label(field: GradeField) -> &'static str {
    match field {
        GradeField::ShadowsLevel => "Shadows",
        GradeField::MidtonesLevel => "Midtones",
        GradeField::HighlightsLevel => "Highlights",
        _ => "Level",
    }
}

fn look_action(current: &Option<String>, step: i32) -> UiAction {
    let mut options: Vec<Option<String>> = vec![None];
    options.extend(GRADE_LOOKS.iter().map(|s| Some((*s).to_string())));
    let index = options
        .iter()
        .position(|o| o.as_deref() == current.as_deref())
        .unwrap_or(0) as i32;
    let len = options.len() as i32;
    let next = (index + step).rem_euclid(len) as usize;
    UiAction::Inspector(InspectorAction::Look(options[next].clone()))
}

fn cycle_row(
    label: &'static str,
    value: &str,
    next: UiAction,
    prev: Option<UiAction>,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let mut row = div().h(px(24.0)).flex().items_center().gap(px(6.0)).child(
        div()
            .w(px(54.0))
            .text_size(px(11.0))
            .text_color(rgb(theme::DARK.text))
            .child(label),
    );
    if let Some(prev) = prev {
        row = row
            .child(small_button("‹", "cycle-prev", false, cx).on_click(action_listener(cx, prev)));
    }
    row = row.child(
        div()
            .flex_1()
            .h(px(24.0))
            .rounded(px(6.0))
            .bg(rgb(theme::DARK.field))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.5))
            .text_color(rgb(theme::DARK.text))
            .truncate()
            .child(SharedString::from(value.to_string())),
    );
    row.child(
        div().child(small_button("›", "cycle-next", false, cx).on_click(action_listener(cx, next))),
    )
}

fn transition_rows(tr: &TransitionDetail, cx: &mut Context<Workspace>) -> gpui::Div {
    let kind_label = match tr.kind.as_str() {
        "dipToBlack" => "Dip to Black",
        "wipe" => "Wipe",
        _ => "Dissolve",
    };
    let next_kind = match tr.kind.as_str() {
        "dissolve" => "dipToBlack",
        "dipToBlack" => "wipe",
        _ => "dissolve",
    };
    div()
        .flex()
        .gap(px(6.0))
        .items_center()
        .child(read_only_line("Kind"))
        .child(
            small_button(kind_label, "transition-kind", false, cx).on_click(action_listener(
                cx,
                UiAction::Inspector(InspectorAction::SetTransitionKind {
                    clip: tr.clip_id,
                    kind: next_kind.to_string(),
                }),
            )),
        )
}

fn wipe_dir_label(dir: &str) -> &'static str {
    match dir {
        "rightToLeft" => "Right → Left",
        "topToBottom" => "Top → Bottom",
        "bottomToTop" => "Bottom → Top",
        _ => "Left → Right",
    }
}

fn next_wipe_dir(dir: &str) -> &'static str {
    let index = WIPE_DIRECTIONS.iter().position(|d| *d == dir).unwrap_or(0);
    WIPE_DIRECTIONS[(index + 1) % WIPE_DIRECTIONS.len()]
}

fn eq_row(d: &InspectorDetail, cx: &mut Context<Workspace>) -> gpui::Div {
    let label = if !d.eq_on {
        "Off".to_string()
    } else {
        d.eq_preset.clone().unwrap_or_else(|| {
            format!(
                "Custom ({:+.0}/{:.0}/{:.0})",
                d.eq_bass, d.eq_mid, d.eq_treble
            )
        })
    };
    // Cycle: Off → presets 0..5 → Off.
    let current = if !d.eq_on {
        None
    } else {
        d.eq_preset
            .as_ref()
            .and_then(|title| EqualizerPreset::ALL.iter().position(|p| p.title() == title))
    };
    let next = match current {
        None => Some(0usize),
        Some(i) if i + 1 < EqualizerPreset::ALL.len() => Some(i + 1),
        Some(_) => None,
    };
    div()
        .h(px(24.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(54.0))
                .text_size(px(11.0))
                .text_color(rgb(theme::DARK.text))
                .child("EQ"),
        )
        .child(
            small_button("Preset", "eq-preset", false, cx).on_click(action_listener(
                cx,
                UiAction::Inspector(InspectorAction::SetEqPreset(next)),
            )),
        )
        .child(read_only_line(&label))
}

// ---- static demo helpers (unchanged from P1) -------------------------------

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
    widgets::fade_row(
        icon,
        label,
        seconds,
        fade_needle(seconds),
        accent_curve && seconds > 0.0,
        rising,
    )
}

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

fn grade_wheels_interactive(
    d: &InspectorDetail,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let knob_for = |kind: WheelKind| -> (f32, f32) {
        if let Some((key, x, y)) = &ui.wheel_draft
            && key == kind.key()
        {
            return ((x * 0.5 + 0.5) as f32, (y * 0.5 + 0.5) as f32);
        }
        let (x, y) = match kind {
            WheelKind::Shadows => d.grade.shadows,
            WheelKind::Midtones => d.grade.midtones,
            WheelKind::Highlights => d.grade.highlights,
        };
        ((x * 0.5 + 0.5) as f32, (y * 0.5 + 0.5) as f32)
    };
    let mut row = div().flex().justify_between().px(px(2.0));
    for (kind, label) in [
        (WheelKind::Shadows, "Shadows"),
        (WheelKind::Midtones, "Midtones"),
        (WheelKind::Highlights, "Highlights"),
    ] {
        let bounds_map = ui.wheel_bounds.clone();
        let key = kind.key();
        let wheel_el = div()
            .id(key)
            .size(px(widgets::WHEEL_SIZE))
            .rounded_full()
            .relative()
            .child(widgets::color_wheel(knob_for(kind)))
            .child(bounds_recorder(bounds_map, key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(
                    move |this: &mut Workspace, event: &MouseDownEvent, _w, cx| {
                        this.inspector_wheel_down(
                            kind,
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                            cx,
                        );
                    },
                ),
            );
        row = row.child(
            div()
                .w(px(84.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .child(wheel_el)
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child(label),
                ),
        );
    }
    row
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

/// The slider action's ratio for the E2E script's direct value setter.
#[allow(dead_code)]
pub fn level_slider_action(field: GradeField) -> SliderAction {
    SliderAction::Grade(field)
}

#[allow(dead_code)]
fn _uses(d: &InspectorDetail) -> &'static str {
    level_slider_label(GradeField::ShadowsLevel);
    let _ = d;
    curve_label(FadeCurve::Linear)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::{FadeEditView, GradeView};

    fn detail() -> InspectorDetail {
        InspectorDetail {
            clip_id: 1,
            clip_kind: ClipKind::Video,
            track_index: 0,
            locked: false,
            grade: GradeView::default(),
            can_paste_grade: false,
            transition: None,
            can_add_dissolve: false,
            speed: 1.0,
            ramp: None,
            text: None,
            transform: None,
            lut: None,
            gain_db: 0.0,
            video_fade: Some(FadeEditView {
                clip_id: 1,
                fade_in: 0.0,
                fade_out: 0.0,
                in_curve: "linear".into(),
                out_curve: "linear".into(),
            }),
            audio_fade: None,
            eq_on: false,
            eq_preset: None,
            eq_bass: 0.0,
            eq_mid: 0.0,
            eq_treble: 0.0,
            eq_cut_rumble: false,
            audio_levels: None,
            track_muted: false,
            track_solo: false,
            track_is_audio: false,
            note: None,
        }
    }

    #[test]
    fn sliders_round_trip_through_their_actions() {
        let d = detail();
        // Continuous sliders: ratio -> action -> ratio.
        for action in [
            SliderAction::Grade(GradeField::Exposure),
            SliderAction::Grade(GradeField::Contrast),
            SliderAction::Grade(GradeField::Saturation),
            SliderAction::Grade(GradeField::Temperature),
            SliderAction::Grade(GradeField::Tint),
            SliderAction::Grade(GradeField::ShadowsLevel),
            SliderAction::Grade(GradeField::LookIntensity),
            SliderAction::TransitionDuration(0),
            SliderAction::TransitionSoftness(0),
            SliderAction::Speed,
            SliderAction::RampStartSpeed,
            SliderAction::RampEndSpeed,
            SliderAction::FadeIn(FadeTarget::Video),
            SliderAction::FadeOut(FadeTarget::Video),
            SliderAction::Gain,
            SliderAction::TextSize,
            SliderAction::TextX,
            SliderAction::TextY,
            SliderAction::TextTracking,
            SliderAction::TransformScale,
            SliderAction::TransformX,
            SliderAction::TransformY,
            SliderAction::TransformRotation,
            SliderAction::Opacity,
        ] {
            for ratio in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let action_out = slider_action_value(action, ratio);
                // The inverse mapping is exercised through the value text
                // and the action range clamps: check the text is formatted.
                let text = slider_value_text(action, ratio, &d);
                assert!(!text.is_empty(), "{action:?} @ {ratio} -> {action_out:?}");
            }
            let _ = slider_ratio(action, &d);
        }
        assert!((slider_ratio(SliderAction::Grade(GradeField::Exposure), &d) - 0.5).abs() < 1e-9);
        assert!((slider_ratio(SliderAction::Speed, &d) - 0.5).abs() < 1e-9);
        assert!((slider_ratio(SliderAction::Gain, &d) - 24.0 / 36.0).abs() < 1e-9);
        // Exact anchors.
        assert_eq!(
            slider_action_value(SliderAction::Grade(GradeField::Exposure), 0.5),
            InspectorAction::Grade {
                field: GradeField::Exposure,
                value: 0.0
            }
        );
        assert_eq!(slider_value_text(SliderAction::Speed, 0.5, &d), "1.00×");
        assert_eq!(
            slider_value_text(SliderAction::Gain, 24.0 / 36.0, &d),
            "+0.0 dB"
        );
        // Inspector edit sliders map onto the editor setters.
        match slider_action_value(SliderAction::TransformRotation, 0.5) {
            InspectorAction::SetTransformRotation(deg) => assert!(deg.abs() < 1e-9),
            other => panic!("unexpected {other:?}"),
        }
        match slider_action_value(SliderAction::Opacity, 0.5) {
            InspectorAction::SetOpacity(p) => assert!((p - 50.0).abs() < 1e-9),
            other => panic!("unexpected {other:?}"),
        }
        match slider_action_value(SliderAction::TextSize, 0.0) {
            InspectorAction::SetTextSize(size) => {
                assert!((size - editroom_editor::document::TEXT_SIZE_RANGE.0).abs() < 1e-9)
            }
            other => panic!("unexpected {other:?}"),
        }
        // The slider spans the editor's whole TEXT_SIZE_RANGE (1..4096), so
        // the ends match the bounds `Editor::set_text_style` enforces.
        assert_eq!(TEXT_SIZE_SLIDER, editroom_editor::document::TEXT_SIZE_RANGE);
        assert!(
            (TEXT_SIZE_SLIDER.0 - 1.0).abs() < 1e-9 && (TEXT_SIZE_SLIDER.1 - 4096.0).abs() < 1e-9
        );
        assert_eq!(
            slider_value_text(SliderAction::TransformRotation, 0.5, &d),
            "+0°"
        );
        assert_eq!(slider_value_text(SliderAction::Opacity, 1.0, &d), "100%");
        // The new sliders invert exactly: the value from the action fed
        // back into the detail recovers the same ratio (including the title
        // size range shared by the action, ratio and value text).
        let mut edited = detail();
        edited.text = Some(crate::view_model::TextDetail {
            string: String::new(),
            font_name: String::new(),
            bold: false,
            size: 110.0,
            color: (1.0, 1.0, 1.0, 1.0),
            x: 0.5,
            y: 0.5,
            tracking: None,
            outline_on: false,
            shadow_on: false,
        });
        edited.transform = Some(crate::view_model::TransformDetail {
            scale: 1.0,
            x: 0.0,
            y: 0.0,
            rotation: 0.0,
            opacity: 1.0,
            blend: None,
            blend_mode: "Normal".into(),
            blend_on: false,
        });
        for ratio in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let size = match slider_action_value(SliderAction::TextSize, ratio) {
                InspectorAction::SetTextSize(size) => size,
                other => panic!("unexpected {other:?}"),
            };
            assert!(
                size >= TEXT_SIZE_SLIDER.0 - 1e-9 && size <= TEXT_SIZE_SLIDER.1 + 1e-9,
                "size {size} stays in the slider range"
            );
            assert_eq!(
                slider_value_text(SliderAction::TextSize, ratio, &edited),
                format!("{size:.0}")
            );
            edited.text.as_mut().unwrap().size = size;
            assert!(
                (slider_ratio(SliderAction::TextSize, &edited) - ratio).abs() < 1e-9,
                "TextSize ratio {ratio}"
            );
            // TextTracking / TextX / TextY.
            let tracking = match slider_action_value(SliderAction::TextTracking, ratio) {
                InspectorAction::SetTextTracking(v) => v.unwrap_or(0.0),
                other => panic!("unexpected {other:?}"),
            };
            edited.text.as_mut().unwrap().tracking = Some(tracking);
            assert!((slider_ratio(SliderAction::TextTracking, &edited) - ratio).abs() < 1e-6);
            edited.text.as_mut().unwrap().x = match slider_action_value(SliderAction::TextX, ratio)
            {
                InspectorAction::SetTextPosition { x: Some(x), .. } => x,
                other => panic!("unexpected {other:?}"),
            };
            assert!((slider_ratio(SliderAction::TextX, &edited) - ratio).abs() < 1e-9);
            edited.text.as_mut().unwrap().y = match slider_action_value(SliderAction::TextY, ratio)
            {
                InspectorAction::SetTextPosition { y: Some(y), .. } => y,
                other => panic!("unexpected {other:?}"),
            };
            assert!((slider_ratio(SliderAction::TextY, &edited) - ratio).abs() < 1e-9);
            // Geometry: scale, x, y, rotation, opacity.
            edited.transform.as_mut().unwrap().scale =
                match slider_action_value(SliderAction::TransformScale, ratio) {
                    InspectorAction::SetTransformScale(scale) => scale,
                    other => panic!("unexpected {other:?}"),
                };
            assert!((slider_ratio(SliderAction::TransformScale, &edited) - ratio).abs() < 1e-9);
            edited.transform.as_mut().unwrap().x =
                match slider_action_value(SliderAction::TransformX, ratio) {
                    InspectorAction::SetTransformOffset { x: Some(x), .. } => x,
                    other => panic!("unexpected {other:?}"),
                };
            assert!((slider_ratio(SliderAction::TransformX, &edited) - ratio).abs() < 1e-9);
            edited.transform.as_mut().unwrap().rotation =
                match slider_action_value(SliderAction::TransformRotation, ratio) {
                    InspectorAction::SetTransformRotation(deg) => deg,
                    other => panic!("unexpected {other:?}"),
                };
            assert!((slider_ratio(SliderAction::TransformRotation, &edited) - ratio).abs() < 1e-9);
            edited.transform.as_mut().unwrap().opacity =
                match slider_action_value(SliderAction::Opacity, ratio) {
                    InspectorAction::SetOpacity(opacity) => opacity / 100.0,
                    other => panic!("unexpected {other:?}"),
                };
            assert!((slider_ratio(SliderAction::Opacity, &edited) - ratio).abs() < 1e-9);
        }
        assert_eq!(
            slider_value_text(SliderAction::TextSize, 1.0, &d),
            format!("{:.0}", TEXT_SIZE_SLIDER.1)
        );
        // Title colour hex round trip and refusal.
        assert_eq!(color_to_hex((1.0, 0.5, 0.0, 1.0)), "#FF8000");
        let (r, g, b, a) = parse_hex_color("#ff8000").unwrap();
        assert!((r - 1.0).abs() < 0.01 && (g - 0.50196).abs() < 0.01 && b == 0.0 && a == 1.0);
        assert_eq!(parse_hex_color("#ff800080").unwrap().3, 128.0 / 255.0);
        assert!(parse_hex_color("red").is_none());
        assert!(parse_hex_color("#12345").is_none());
        assert!(parse_hex_color("#zzzzzz").is_none());
        // Curve cycling.
        assert_eq!(next_curve("linear"), FadeCurve::EaseIn);
        assert_eq!(next_curve("easeIn"), FadeCurve::EaseOut);
        assert_eq!(next_curve("easeOut"), FadeCurve::Smooth);
        assert_eq!(next_curve("smooth"), FadeCurve::Linear);
        // Wipe directions cycle through all four and wrap.
        let mut dir = "leftToRight";
        for _ in 0..4 {
            dir = next_wipe_dir(dir);
        }
        assert_eq!(dir, "leftToRight");
    }
}

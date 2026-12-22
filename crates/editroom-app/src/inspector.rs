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
    Bounds, ClickEvent, Context, MouseButton, MouseDownEvent, Pixels, SharedString, div,
    prelude::*, px,
};

use editroom_project::captions::CaptionAlign;
use editroom_project::{CaptionStyle, EqualizerPreset, FadeCurve, Rgba, TextShadow};

use crate::actions::{
    CaptionSlider, CaptionStyleChange, FadeTarget, GradeField, InspectorAction, SliderAction,
    WheelKind,
};
use crate::content::{CaptionSection, UiAction, Workspace, action_listener};
use crate::context_menu::block_popup_mouse_down;
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::state::{CaptionColorTarget, TextFocus, UiState};
use crate::theme;
use crate::view_model::{
    CaptionBlockView, CaptionStatusView, CaptionsView, ClipKind, FadeEditView, InspectorDetail,
    InspectorState, TransitionDetail,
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
    i18n::t(match c {
        FadeCurve::Linear => Key::InspectorCurveLinear,
        FadeCurve::EaseIn => Key::InspectorCurveEaseIn,
        FadeCurve::EaseOut => Key::InspectorCurveEaseOut,
        FadeCurve::Smooth => Key::InspectorCurveSmooth,
    })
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
        // Caption sliders are applied by the caption panel through
        // `caption_slider_change` (their ranges and units depend on the
        // caption style and the project size); this mapping is never used
        // for them.
        SliderAction::Caption(_) => InspectorAction::Unsupported("caption style slider"),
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
        SliderAction::Caption(_) => 0.0,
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
        SliderAction::Caption(_) => String::new(),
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

// ---- caption sliders (issue 35) ---------------------------------------------

/// The value, range and logarithmic flag of a caption slider for `style`
/// (`InspectorView.swift:150–227`). X and Y are in frame pixels relative to
/// the caption's resting position, so they depend on the project size.
pub fn caption_slider_value_range(
    action: CaptionSlider,
    style: &CaptionStyle,
    width: f64,
    height: f64,
) -> (f64, (f64, f64), bool) {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let rest_y = CaptionStyle::default().y;
    let shadow = style.shadow.clone().unwrap_or(TextShadow {
        on: false,
        ..TextShadow::default()
    });
    match action {
        CaptionSlider::Size => (style.size, CaptionStyle::SIZE_RANGE, true),
        CaptionSlider::Tracking => (
            style.tracking.unwrap_or(0.0),
            CaptionStyle::TRACKING_RANGE,
            false,
        ),
        CaptionSlider::ShadowOpacity => (shadow.opacity * 100.0, (0.0, 100.0), false),
        CaptionSlider::ShadowBlur => (shadow.blur, (0.0, 60.0), false),
        CaptionSlider::ShadowDistance => (shadow.distance, (0.0, 60.0), false),
        CaptionSlider::ShadowAngle => (shadow.angle.unwrap_or(180.0), (0.0, 360.0), false),
        CaptionSlider::X => {
            let rest_x = CaptionStyle::resting_across(style.alignment());
            (
                (style.across() - rest_x) * w,
                (-rest_x * w, (1.0 - rest_x) * w),
                false,
            )
        }
        CaptionSlider::Y => (
            (style.y - rest_y) * h,
            ((0.1 - rest_y) * h, (0.95 - rest_y) * h),
            false,
        ),
    }
}

/// A caption slider's 0…1 knob position for the current style (the same
/// linear / logarithmic mapping as the timeline's `needle`, in f64).
pub fn caption_slider_ratio(
    action: CaptionSlider,
    style: &CaptionStyle,
    width: f64,
    height: f64,
) -> f64 {
    let (value, (lo, hi), logarithmic) = caption_slider_value_range(action, style, width, height);
    // The same linear/logarithmic knob mapping as the timeline's `needle`,
    // in f64 so the ratio round-trips without f32 drift.
    if logarithmic && lo > 0.0 {
        (value.max(lo).min(hi) / lo).ln() / (hi / lo).ln()
    } else {
        (value - lo) / (hi - lo)
    }
    .clamp(0.0, 1.0)
}

/// The value a caption slider's 0…1 knob position means, in the range's own
/// units.
pub fn caption_slider_value(
    action: CaptionSlider,
    ratio: f64,
    style: &CaptionStyle,
    width: f64,
    height: f64,
) -> f64 {
    let (_, (lo, hi), logarithmic) = caption_slider_value_range(action, style, width, height);
    let ratio = ratio.clamp(0.0, 1.0);
    if logarithmic && lo > 0.0 {
        lo * (hi / lo).powf(ratio)
    } else {
        lo + ratio * (hi - lo)
    }
}

/// The caption slider's readout: Size as a whole point, Tracking as a %
/// with one decimal only when it has one, shadow opacity as %, angle as °,
/// X/Y as whole pixels (`InspectorView.swift:150–227` format closures).
pub fn caption_slider_text(
    action: CaptionSlider,
    ratio: f64,
    style: &CaptionStyle,
    width: f64,
    height: f64,
) -> String {
    let value = caption_slider_value(action, ratio, style, width, height);
    match action {
        CaptionSlider::Size => format!("{}", value.round() as i64),
        CaptionSlider::Tracking => {
            let r = (value * 10.0).round() / 10.0;
            if (r - r.round()).abs() < 1e-9 {
                format!("{}%", r.round() as i64)
            } else {
                format!("{r:.1}%")
            }
        }
        CaptionSlider::ShadowOpacity => format!("{}%", value.round() as i64),
        CaptionSlider::ShadowBlur | CaptionSlider::ShadowDistance => {
            format!("{}", value.round() as i64)
        }
        CaptionSlider::ShadowAngle => format!("{}°", value.round() as i64),
        CaptionSlider::X | CaptionSlider::Y => format!("{}", value.round() as i64),
    }
}

/// The style change a caption slider's 0…1 knob position makes, with the
/// original's rounding and nil-at-default rules (X at 0 px clears `x`, Y is
/// `restY + px/H`, an angle of 180° is `None`).
pub fn caption_slider_change(
    action: CaptionSlider,
    ratio: f64,
    style: &CaptionStyle,
    width: f64,
    height: f64,
) -> CaptionStyleChange {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let value = caption_slider_value(action, ratio, style, w, h);
    match action {
        CaptionSlider::Size => CaptionStyleChange::Size(value.round()),
        CaptionSlider::Tracking => CaptionStyleChange::Tracking(Some(value)),
        CaptionSlider::ShadowOpacity => CaptionStyleChange::ShadowOpacity(value / 100.0),
        CaptionSlider::ShadowBlur => CaptionStyleChange::ShadowBlur(value),
        CaptionSlider::ShadowDistance => CaptionStyleChange::ShadowDistance(value),
        CaptionSlider::ShadowAngle => {
            let rounded = value.round();
            CaptionStyleChange::ShadowAngle(if (rounded - 180.0).abs() < 0.5 {
                None
            } else {
                Some(rounded)
            })
        }
        CaptionSlider::X => {
            let rest_x = CaptionStyle::resting_across(style.alignment());
            let rounded = value.round();
            CaptionStyleChange::X(if rounded == 0.0 {
                None
            } else {
                Some(rest_x + rounded / w)
            })
        }
        CaptionSlider::Y => {
            let rest_y = CaptionStyle::default().y;
            CaptionStyleChange::Y(rest_y + value.round() / h)
        }
    }
}

/// The caption inspector's label column width (wider than the clip rows:
/// "Word highlight" needs room; Japanese widens through `label_width`).
const CAPTION_LABEL_WIDTH: f32 = 84.0;

/// A caption slider row: label, thin slider bound to `slider_bounds` and the
/// value box. The drag previews through `UiState::slider_draft` and applies
/// once on release (like the clip inspector's sliders), so a drag is one
/// undo step.
#[allow(clippy::too_many_arguments)]
fn caption_slider_row(
    id: &'static str,
    label: &'static str,
    action: CaptionSlider,
    style: &CaptionStyle,
    width: f64,
    height: f64,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let model_ratio = caption_slider_ratio(action, style, width, height);
    let draft = ui
        .slider_draft
        .as_ref()
        .filter(|(k, _)| k == id)
        .map(|(_, v)| *v);
    let ratio = draft.unwrap_or(model_ratio) as f32;
    let value_text = caption_slider_text(action, ratio as f64, style, width, height);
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
                    this.inspector_slider_down(
                        id,
                        SliderAction::Caption(action),
                        f32::from(event.position.x),
                        cx,
                    );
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
                .w(px(i18n::label_width(CAPTION_LABEL_WIDTH)))
                .flex_none()
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
                .truncate()
                .child(label),
        )
        .child(track)
        .child(widgets::value_box(&value_text, 56.0))
}

/// A small button that only runs `action` while `enabled` (dimmed when not).
fn caption_button(
    label: &'static str,
    id: &'static str,
    active: bool,
    enabled: bool,
    action: UiAction,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let button = small_button(label, id, active, cx);
    if enabled {
        button.on_click(action_listener(cx, action))
    } else {
        button.opacity(0.4)
    }
}

/// The caption rows' Apply button: enabled only while its own field holds
/// focus (an unfocused Apply would be a no-op, so it is dimmed and inert).
/// Enabled, its press stops propagation so the root's click-elsewhere blur
/// does not clear the draft before the click applies it; disabled, it does
/// not stop propagation, so pressing it blurs any other focused field like
/// any other click outside.
fn caption_apply_button(
    label: &'static str,
    id: &'static str,
    enabled: bool,
    action: UiAction,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let button = small_button(label, id, false, cx);
    if enabled {
        button
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_: &mut Workspace, _: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation();
                }),
            )
            .on_click(action_listener(cx, action))
    } else {
        button.opacity(0.4)
    }
}

/// One caption colour row (`captionColorRow`, `InspectorView.swift:180–202`):
/// label, an optional eye to turn the part on/off, the swatch, the hex field
/// and Apply. The hex field edits its colour through
/// `TextFocus::CaptionColor` with `UiState::caption_color_target`.
#[allow(clippy::too_many_arguments)]
fn caption_color_row(
    label: &'static str,
    id: &'static str,
    field_id: &'static str,
    apply_id: &'static str,
    target: CaptionColorTarget,
    color: Rgba,
    on: Option<bool>,
    toggle: Option<CaptionStyleChange>,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let dim = on == Some(false);
    let focused = ui.text_focus == TextFocus::CaptionColor && ui.caption_color_target == target;
    let shown = if focused {
        format!("{}|", ui.caption_color)
    } else {
        color_to_hex((color.r, color.g, color.b, color.a))
    };
    let swatch = {
        let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        (channel(color.r) << 16) | (channel(color.g) << 8) | channel(color.b)
    };
    let mut row = div()
        .h(px(theme::FADE_ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(i18n::label_width(CAPTION_LABEL_WIDTH)))
                .flex_none()
                .text_size(px(11.0))
                .text_color(rgb(if dim {
                    theme::p().text_faint
                } else {
                    theme::p().text
                }))
                .truncate()
                .child(label),
        );
    if let (Some(on), Some(toggle)) = (on, toggle) {
        let icon = if on { Icon::Eye } else { Icon::EyeSlash };
        row = row.child(
            widgets::icon_button(icon, 16.0, true)
                .id(SharedString::from(format!("{id}-eye")))
                .on_click(action_listener(cx, UiAction::CaptionStyle(toggle))),
        );
    }
    // The colour well opens the palette popover (original `ColorField` is
    // a `ColorPicker` well — here our own palette plus the hex field below
    // for custom colours). While the part is off (dimmed) it is inert, as
    // the original's `dimmedWell`.
    let swatch_key = crate::content::caption_swatch_key(target);
    let picker_open = ui.caption_color_picker == Some(target);
    let mut swatch_button = div()
        .id(swatch_key)
        .flex_none()
        .w(px(18.0))
        .h(px(18.0))
        .p(px(2.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .relative()
        .child(
            div()
                .size(px(14.0))
                .rounded(px(3.0))
                .bg(rgb(swatch))
                .border_1()
                .border_color(theme::ink(theme::p().stroke_alpha)),
        )
        .child(bounds_recorder(ui.caption_field_bounds.clone(), swatch_key));
    if dim {
        swatch_button = swatch_button.opacity(0.5);
    } else {
        swatch_button = swatch_button
            .border_1()
            .border_color(if picker_open {
                rgb(theme::p().accent)
            } else {
                gpui::transparent_black()
            })
            .on_click(action_listener(cx, UiAction::CaptionColorPicker(target)));
    }
    row = row
        .child(swatch_button)
        .child(
            div()
                .id(field_id)
                .flex_1()
                .min_w_0()
                .h(px(22.0))
                .px(px(7.0))
                .rounded(px(6.0))
                .bg(rgb(theme::p().field))
                .border_1()
                .border_color(if focused {
                    rgb(theme::p().accent)
                } else {
                    theme::ink(theme::p().stroke_alpha)
                })
                .flex()
                .items_center()
                .text_size(px(10.0))
                .font_family(theme::MONO)
                .text_color(rgb(theme::p().text))
                .opacity(if dim { 0.5 } else { 1.0 })
                .relative()
                .truncate()
                .child(SharedString::from(shown))
                .child(bounds_recorder(ui.caption_field_bounds.clone(), field_id))
                .on_click(action_listener(cx, UiAction::CaptionFocusColor(target))),
        )
        .child(caption_apply_button(
            i18n::t(Key::CommonApply),
            apply_id,
            focused,
            UiAction::CaptionColorApply(target),
            cx,
        ));
    row
}

/// The caption text field's wrap width in points (the inspector column is
/// 320 pt, minus its 14 pt side padding and the field's 8 pt padding).
pub(crate) const CAPTION_TEXT_WRAP_WIDTH: f32 = 268.0;
/// One line of the caption text field, in points.
pub(crate) const CAPTION_TEXT_LINE_HEIGHT: f32 = 15.0;
/// The field's top+bottom padding, in points.
pub(crate) const CAPTION_TEXT_PAD_Y: f32 = 6.0;
/// The focused caption text field's left+right padding and border, in points:
/// the text rows start inside both (the field is `border_1` + `px(8)`).
pub(crate) const CAPTION_TEXT_PAD_X: f32 = 8.0;
pub(crate) const CAPTION_TEXT_BORDER: f32 = 1.0;

/// A conservative per-character width for wrapping the caption text field:
/// wide enough that a line we keep fits the real glyphs (the field clips
/// anything wider), and CJK characters count as full em.
pub(crate) fn caption_char_width(ch: char) -> f32 {
    if ch.is_whitespace() {
        3.4
    } else if ch.is_ascii() {
        7.4
    } else {
        12.0
    }
}

/// The byte offset in `input.text` under a point `(x, y)` given in the
/// focused caption text field's own coordinates (origin at the top-left of
/// the field's recorded bounds). Uses the same wrap [`wrapped_lines`] with
/// [`CAPTION_TEXT_WRAP_WIDTH`] / [`caption_char_width`] and the same
/// [`visible_line_window`] as the painter, so a click lands where the glyph
/// looked: rows are [`CAPTION_TEXT_LINE_HEIGHT`] tall inside the border and
/// padding (a click above the first or below the last visible row clamps to
/// that row), and the column is the nearest character boundary by the same
/// conservative per-character widths (an exact half rounds toward the line
/// start). The result is always on a UTF-8 char boundary. Note the widths
/// are the painter's estimates, not shaped glyph advances (as for wrapping),
/// so the hit can be off by a few points in a wide or proportional font.
pub(crate) fn caption_text_hit(input: &crate::text_input::TextInput, x: f32, y: f32) -> usize {
    let Some(line) = caption_text_visible_line(input, y) else {
        return 0;
    };
    caption_text_offset_on_line(&input.text, line, caption_text_column_x(x))
}

/// [`caption_text_hit`] for the unfocused caption text field: its compact
/// box paints with `.line_clamp(4)`, which always starts at the first
/// display line (no scrolled window follows a cursor there). Text with
/// more than four wrapped lines therefore shows lines 0..4, not the last
/// four lines the focused field would scroll to after the cursor is seeded
/// at the end. The row/column model is otherwise identical.
pub(crate) fn caption_text_hit_from_top(
    input: &crate::text_input::TextInput,
    x: f32,
    y: f32,
) -> usize {
    let Some(line) = caption_text_visible_line_from(input, y, true) else {
        return 0;
    };
    caption_text_offset_on_line(&input.text, line, caption_text_column_x(x))
}

/// The visible display line `(start, end)` at field-relative `y` for the
/// focused caption text field: rows are [`CAPTION_TEXT_LINE_HEIGHT`] tall
/// inside the border and top padding, clamped into the 1–4 line window
/// [`crate::text_input::visible_line_window`] shows for the cursor.
/// Shared by the click hit tests so they all map a point through the
/// painter's geometry.
fn caption_text_visible_line(
    input: &crate::text_input::TextInput,
    y: f32,
) -> Option<(usize, usize)> {
    caption_text_visible_line_from(input, y, false)
}

/// [`caption_text_visible_line`] with the window source explicit:
/// `from_top` is the unfocused `.line_clamp(4)` box (first at most
/// [`crate::text_input::MAX_VISIBLE_LINES`] display lines); otherwise the
/// focused field's cursor-following [`crate::text_input::visible_line_window`].
fn caption_text_visible_line_from(
    input: &crate::text_input::TextInput,
    y: f32,
    from_top: bool,
) -> Option<(usize, usize)> {
    use crate::text_input::{MAX_VISIBLE_LINES, visible_line_window, wrapped_lines};
    let lines = wrapped_lines(&input.text, CAPTION_TEXT_WRAP_WIDTH, caption_char_width);
    let (first, last) = if from_top {
        (0, lines.len().min(MAX_VISIBLE_LINES))
    } else {
        visible_line_window(&lines, input.cursor)
    };
    let rows = (last - first).max(1);
    let text_y = y - (CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_Y);
    let row = if text_y <= 0.0 {
        0
    } else {
        ((text_y / CAPTION_TEXT_LINE_HEIGHT).floor() as usize).min(rows - 1)
    };
    let index = (first + row).min(lines.len().saturating_sub(1));
    lines.get(index).copied()
}

/// The text-area x offset for a field-relative `x` (past the border and
/// the horizontal padding).
fn caption_text_column_x(x: f32) -> f32 {
    x - (CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_X)
}

/// The nearest character boundary on one display line to `text_x` (an
/// exact half rounds toward the line start), always on a UTF-8 boundary.
/// Shared by [`caption_text_hit`] and the drag auto-scroll line step.
pub(crate) fn caption_text_offset_on_line(
    text: &str,
    (line_start, line_end): (usize, usize),
    text_x: f32,
) -> usize {
    let mut acc = 0.0_f32;
    let mut best = (line_start, text_x.abs());
    for (i, ch) in text[line_start..line_end].char_indices() {
        acc += caption_char_width(ch).max(0.0);
        let at = line_start + i + ch.len_utf8();
        let distance = (text_x - acc).abs();
        if distance < best.1 {
            best = (at, distance);
        }
    }
    best.0
}

/// The byte offset of the character whose advance cell contains the
/// field-relative point `(x, y)`: same rows, visible-line window and
/// conservative per-character widths as [`caption_text_hit`], but the
/// character under the pointer rather than the nearest boundary (clamped to
/// the row's first/last character; `None` on an empty row). Used by
/// double-click word selection so clicking either half of a character names
/// that character. Always on a UTF-8 char boundary.
pub(crate) fn caption_text_char_hit(
    input: &crate::text_input::TextInput,
    x: f32,
    y: f32,
) -> Option<usize> {
    caption_text_char_hit_from(input, x, y, false)
}

/// [`caption_text_char_hit`] for the unfocused field's `.line_clamp(4)`
/// box: the window always starts at the first display line (see
/// [`caption_text_hit_from_top`]).
pub(crate) fn caption_text_char_hit_from_top(
    input: &crate::text_input::TextInput,
    x: f32,
    y: f32,
) -> Option<usize> {
    caption_text_char_hit_from(input, x, y, true)
}

fn caption_text_char_hit_from(
    input: &crate::text_input::TextInput,
    x: f32,
    y: f32,
    from_top: bool,
) -> Option<usize> {
    let (line_start, line_end) = caption_text_visible_line_from(input, y, from_top)?;
    if line_start == line_end {
        return None;
    }
    let text_x = caption_text_column_x(x);
    let mut acc = 0.0_f32;
    let mut last = line_start;
    for (i, ch) in input.text[line_start..line_end].char_indices() {
        let start = line_start + i;
        last = start;
        let width = caption_char_width(ch).max(0.0);
        if text_x < acc + width {
            return Some(start);
        }
        acc += width;
    }
    Some(last)
}

/// One piece of a painted caption text field line: a run of text (possibly
/// selected) or the cursor bar.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CaptionPiece {
    Text { text: String, selected: bool },
    Cursor,
}

/// Splits one display line of `input` into painted pieces: selection runs
/// get `selected`, and the cursor bar is placed at the cursor's byte offset
/// (before the first run when it sits at the line start, after a run it
/// ends on, or alone on an empty line). Pure so the piece order is tested.
pub(crate) fn caption_line_pieces(
    input: &crate::text_input::TextInput,
    line_start: usize,
    line_end: usize,
) -> Vec<CaptionPiece> {
    let line_start = line_start.min(input.text.len());
    let line_end = line_end.min(input.text.len()).max(line_start);
    let selection = input.selection();
    let cursor = input.cursor;
    // A soft-wrapped boundary is shared by the two lines' byte ranges (the
    // first line ends where the next starts): the cursor belongs to the
    // later line there, and only stays at a line's end for an explicit
    // newline or the end of the text.
    let end_owns_cursor =
        line_end >= input.text.len() || input.text.as_bytes().get(line_end) == Some(&b'\n');
    let cursor_on_line =
        cursor >= line_start && (cursor < line_end || (cursor == line_end && end_owns_cursor));
    let mut cuts = vec![line_start, line_end];
    if let Some((sel_start, sel_end)) = selection {
        for edge in [sel_start, sel_end] {
            if edge > line_start && edge < line_end {
                cuts.push(edge);
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut pieces = Vec::new();
    if cursor_on_line && cursor == line_start {
        pieces.push(CaptionPiece::Cursor);
    }
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let selected =
            selection.is_some_and(|(sel_start, sel_end)| start >= sel_start && end <= sel_end);
        pieces.push(CaptionPiece::Text {
            text: input.text[start..end].to_string(),
            selected,
        });
        if cursor_on_line && cursor == end {
            pieces.push(CaptionPiece::Cursor);
        }
    }
    pieces
}

/// The caption text field: unfocused it shows the caption's words (compact
/// box); focused it shows the multi-line buffer (`TextInput`) wrapped to the
/// column, one to four lines tall (SwiftUI `lineLimit(1...4)`), with the
/// selection highlighted and the cursor bar at its position. Every edit is
/// live (`set_caption_text`); plain ↩ commits, ⇧↩ inserts a newline, Esc
/// rolls the draft back.
fn caption_text_field(
    block_text: &str,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let focused = ui.text_focus == TextFocus::CaptionText;
    let field_border = if focused {
        rgb(theme::p().accent)
    } else {
        theme::ink(theme::p().stroke_alpha)
    };
    if !focused {
        return div()
            .id("caption-text-field")
            .flex_none()
            .w_full()
            .min_w_0()
            .min_h(px(28.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(rgb(theme::p().field))
            .border_1()
            .border_color(field_border)
            .flex()
            .items_center()
            .text_size(px(12.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(theme::p().text))
            .line_clamp(4)
            .child(SharedString::from(block_text.to_string()))
            .relative()
            .child(bounds_recorder(
                ui.caption_field_bounds.clone(),
                "caption-text-field",
            ))
            // A click on the unfocused field focuses it and puts the cursor
            // at the clicked character (a double/triple click selects the
            // word / logical line), instead of the old focus-at-the-end
            // action (issue 44). Keyboard-generated clicks still focus only.
            .on_click(
                cx.listener(|this: &mut Workspace, event: &ClickEvent, _window, cx| {
                    this.on_caption_text_click(event, cx);
                }),
            );
    }
    let input = &ui.caption_text;
    let lines =
        crate::text_input::wrapped_lines(&input.text, CAPTION_TEXT_WRAP_WIDTH, caption_char_width);
    let (first, last) = crate::text_input::visible_line_window(&lines, input.cursor);
    let visible = (last - first).max(1);
    let height = CAPTION_TEXT_PAD_Y * 2.0 + visible as f32 * CAPTION_TEXT_LINE_HEIGHT;
    let mut field = div()
        .id("caption-text-field")
        .flex_none()
        .w_full()
        .min_w_0()
        .h(px(height))
        .px(px(8.0))
        .py(px(CAPTION_TEXT_PAD_Y))
        .rounded(px(8.0))
        .bg(rgb(theme::p().field))
        .border_1()
        .border_color(field_border)
        .flex()
        .flex_col()
        .overflow_hidden()
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(theme::p().text))
        .relative()
        .child(bounds_recorder(
            ui.caption_field_bounds.clone(),
            "caption-text-field",
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(
                |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
                    this.caption_text_mouse_down(event, cx);
                },
            ),
        )
        // The focused field's mouse-down handles single clicks and
        // word/line selection; the click listener additionally catches the
        // one-frame double/triple-click race where the press hit the old
        // unfocused frame but the click lands on the newly focused hitbox
        // (the old Focus action only early-returned there). A single click
        // does nothing here (no toggle/reselect), and a moved click (a
        // double/triple-click drag) is ignored so the dragged selection is
        // not collapsed back to one word/line on release.
        .on_click(
            cx.listener(|this: &mut Workspace, event: &ClickEvent, _window, cx| {
                this.on_caption_text_focused_click(event, cx);
            }),
        );
    for &(line_start, line_end) in &lines[first..last] {
        let mut row = div()
            .h(px(CAPTION_TEXT_LINE_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .whitespace_nowrap()
            .overflow_hidden();
        for piece in caption_line_pieces(input, line_start, line_end) {
            match piece {
                CaptionPiece::Cursor => {
                    // The bar is an inline 1.5 pt flex item, so the runs
                    // after it on this row paint 1.5 pt to the right of the
                    // wrap/hit geometry (`caption_text_hit` measures the
                    // text runs alone; the cursor is excluded). The hit can
                    // therefore be up to 1.5 pt off on the runs following a
                    // mid-line cursor — less than half the narrowest
                    // conservative char width (space 3.4 / 2 = 1.7 pt).
                    row = row.child(
                        div()
                            .flex_none()
                            .w(px(1.5))
                            .h(px(13.0))
                            .bg(rgb(theme::p().text)),
                    );
                }
                CaptionPiece::Text { text, selected } => {
                    let span = div()
                        .flex_none()
                        .whitespace_nowrap()
                        .when(selected, |d| {
                            d.bg(rgb(theme::p().accent))
                                .text_color(rgb(theme::p().on_text))
                                .rounded(px(2.0))
                        })
                        .child(SharedString::from(text));
                    row = row.child(span);
                }
            }
        }
        field = field.child(row);
    }
    field
}

/// The font picker's filtered choices: the System entry (empty family) first
/// when the query matches its label, then every family whose name contains
/// the query (case-insensitive). Pure so the filter is tested.
pub(crate) fn caption_font_choices(
    fonts: &[String],
    query: &str,
    system_label: &str,
) -> Vec<String> {
    let needle = query.trim().to_lowercase();
    let matches = |family: &str| {
        if needle.is_empty() {
            return true;
        }
        let shown = if family.is_empty() {
            system_label
        } else {
            family
        };
        shown.to_lowercase().contains(&needle)
    };
    let mut choices = Vec::with_capacity(fonts.len() + 1);
    if matches("") {
        choices.push(String::new());
    }
    for family in fonts {
        if !family.is_empty() && matches(family) {
            choices.push(family.clone());
        }
    }
    choices
}

/// The font picker popover's size (original `FontList` 260×360).
pub(crate) const FONT_PICKER_WIDTH: f32 = 260.0;
pub(crate) const FONT_PICKER_HEIGHT: f32 = 360.0;
pub(crate) const FONT_PICKER_ROW_HEIGHT: f32 = 28.0;
/// The list area under the 34 pt search row.
pub(crate) const FONT_PICKER_LIST_HEIGHT: f32 = FONT_PICKER_HEIGHT - 34.0;
/// The colour palette popover's size (6 columns × 2 rows of 22 pt swatches).
pub(crate) const PALETTE_PICKER_WIDTH: f32 = 168.0;
pub(crate) const PALETTE_PICKER_HEIGHT: f32 = 64.0;

/// Where a popover card opens for an anchor (its button's laid-out bounds):
/// below it, left-aligned, flipped above and clamped inside the window when
/// it would overflow.
pub(crate) fn popover_position(
    anchor: Option<gpui::Bounds<Pixels>>,
    viewport: (f32, f32),
    width: f32,
    height: f32,
) -> (f32, f32) {
    let (vw, vh) = (
        if viewport.0.is_finite() && viewport.0 > 0.0 {
            viewport.0
        } else {
            1280.0
        },
        if viewport.1.is_finite() && viewport.1 > 0.0 {
            viewport.1
        } else {
            800.0
        },
    );
    let margin = 6.0_f32;
    let (ax, ay, aw, ah) = match anchor {
        Some(bounds) => (
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ),
        None => (vw - width - margin, 120.0, 0.0, 0.0),
    };
    let max_x = (vw - width - margin).max(margin);
    let max_y = (vh - height - margin).max(margin);
    let x = ax.min(ax + aw).clamp(margin, max_x);
    let mut y = ay + ah + 4.0;
    if y + height > vh - margin {
        y = ay - height - 4.0;
    }
    let y = y.clamp(margin, max_y);
    (x, y)
}

/// The font picker popover card (rendered at the window root, like the
/// context menu, so the inspector's clipping body never cuts it): search
/// row + windowed font list. Clicking a row picks the family; the search
/// field takes the keyboard; Esc / a click outside closes it.
pub(crate) fn caption_font_overlay(
    style: &CaptionStyle,
    ui: &UiState,
    viewport: (f32, f32),
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let anchor = ui
        .caption_field_bounds
        .lock()
        .ok()
        .and_then(|bounds| bounds.get("caption-font-picker").copied());
    let (x, y) = popover_position(anchor, viewport, FONT_PICKER_WIDTH, FONT_PICKER_HEIGHT);
    let system_label = i18n::t(Key::InspectorCaptionFontSystem);
    let choices = caption_font_choices(&ui.caption_fonts, &ui.caption_font_query, system_label);
    let selected_family = style.font_name.clone().unwrap_or_default();
    let search_focused = ui.text_focus == TextFocus::CaptionFontSearch;
    let query_shown = if ui.caption_font_query.is_empty() && !search_focused {
        i18n::t(Key::InspectorCaptionSearchFonts).to_string()
    } else if search_focused {
        format!("{}|", ui.caption_font_query)
    } else {
        ui.caption_font_query.clone()
    };
    let search_color = if ui.caption_font_query.is_empty() && !search_focused {
        rgb(theme::p().text_faint)
    } else {
        rgb(theme::p().text)
    };
    let mut list = div()
        .id("caption-font-list")
        .flex_1()
        .min_h_0()
        .relative()
        .overflow_hidden()
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _w, cx| {
            this.on_caption_font_scroll(event, cx);
        }));
    if choices.is_empty() {
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(12.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text_faint))
                .child(i18n::t(Key::InspectorCaptionNoFontsMatch)),
        );
    } else {
        let row_h = FONT_PICKER_ROW_HEIGHT;
        let first = ((ui.caption_font_scroll / row_h).floor() as usize).min(choices.len() - 1);
        let visible = ((FONT_PICKER_LIST_HEIGHT / row_h).ceil() as usize) + 1;
        let offset = ui.caption_font_scroll - first as f32 * row_h;
        let mut rows = div().flex().flex_col().mt(px(-offset));
        for (slot, family) in choices.iter().enumerate().skip(first).take(visible) {
            let label = if family.is_empty() {
                system_label.to_string()
            } else {
                family.clone()
            };
            let selected = family == &selected_family;
            let mut row = div()
                .id(SharedString::from(format!("caption-font-row-{slot}")))
                .h(px(row_h))
                .px(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(13.0))
                .text_color(rgb(theme::p().text));
            row = if family.is_empty() {
                row
            } else {
                row.font_family(SharedString::from(family.clone()))
            };
            row = row
                .child(div().min_w_0().truncate().child(SharedString::from(label)))
                .when(selected, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .text_size(px(10.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::p().accent))
                            .child("✓"),
                    )
                })
                .on_click(action_listener(
                    cx,
                    UiAction::CaptionPickFont(family.clone()),
                ));
            rows = rows.child(row);
        }
        list = list.child(rows);
    }
    block_popup_mouse_down(
        div()
            .id("caption-font-picker-card")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(FONT_PICKER_WIDTH))
            .h(px(FONT_PICKER_HEIGHT))
            .rounded(px(8.0))
            .bg(rgb(theme::p().panel))
            .border_1()
            .border_color(theme::ink(theme::p().stroke_alpha))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(widgets::bounds_slot(ui.caption_font_picker_bounds.clone()))
            .child(
                div()
                    .id("caption-font-search")
                    .flex_none()
                    .h(px(34.0))
                    .px(px(10.0))
                    .border_b_1()
                    .border_color(theme::ink(theme::p().stroke_alpha))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(crate::icons::icon(
                        Icon::Search,
                        11.0,
                        rgb(theme::p().text_faint),
                    ))
                    .child(
                        div()
                            .id("caption-font-search-field")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(search_color)
                            .child(SharedString::from(query_shown))
                            .on_click(action_listener(
                                cx,
                                UiAction::Focus(TextFocus::CaptionFontSearch),
                            )),
                    ),
            )
            .child(list),
        cx,
    )
}
/// The caption colour palette popover card (rendered at the window root):
/// six columns of swatches; clicking one applies it and closes the card.
pub(crate) fn caption_color_overlay(
    ui: &UiState,
    viewport: (f32, f32),
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let Some(target) = ui.caption_color_picker else {
        return div().id("caption-color-picker-empty");
    };
    let anchor = ui.caption_field_bounds.lock().ok().and_then(|bounds| {
        bounds
            .get(crate::content::caption_swatch_key(target))
            .copied()
    });
    let (x, y) = popover_position(
        anchor,
        viewport,
        PALETTE_PICKER_WIDTH,
        PALETTE_PICKER_HEIGHT,
    );
    let mut card = div()
        .id("caption-color-picker-card")
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(PALETTE_PICKER_WIDTH))
        .h(px(PALETTE_PICKER_HEIGHT))
        .p(px(8.0))
        .rounded(px(8.0))
        .bg(rgb(theme::p().panel))
        .border_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(widgets::bounds_slot(ui.caption_color_picker_bounds.clone()));
    let count = crate::actions::CAPTION_PALETTE.len();
    let mut index = 0usize;
    while index < count {
        let mut row = div().flex().flex_none().gap(px(4.0));
        for slot in index..(index + 6).min(count) {
            let hex_value = crate::actions::CAPTION_PALETTE[slot];
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "caption-swatch-{}-{slot}",
                        target.key()
                    )))
                    .size(px(22.0))
                    .rounded(px(4.0))
                    .bg(rgb(hex_value))
                    .border_1()
                    .border_color(theme::ink(theme::p().stroke_alpha))
                    .on_click(action_listener(
                        cx,
                        UiAction::CaptionPickSwatch(target, slot as u8),
                    )),
            );
        }
        card = card.child(row);
        index += 6;
    }
    block_popup_mouse_down(card, cx)
}

/// A section header row of the caption inspector: the fold toggle (chevron,
/// title, and a dot while a marked section is folded) and the section's
/// right-hand controls.
fn caption_section_row<R: IntoElement>(
    title: &'static str,
    id: &'static str,
    open: bool,
    marked: bool,
    section: CaptionSection,
    right: R,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .pt(px(12.0))
        .child(
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(16.0))
                .child(
                    div()
                        .flex_none()
                        .w(px(8.0))
                        .text_size(px(8.0))
                        .text_color(rgb(theme::p().text_faint))
                        .child(if open { "▾" } else { "▸" }),
                )
                .child(widgets::section_label(title, rgb(theme::p().text_dim)))
                .when(marked && !open, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .size(px(5.0))
                            .rounded_full()
                            .bg(rgb(theme::p().accent)),
                    )
                })
                .on_click(action_listener(cx, UiAction::CaptionToggleSection(section))),
        )
        .child(right)
}

/// A faint hint line under a caption control (notes, status, help).
fn caption_hint_line(text: impl Into<SharedString>, dim: bool) -> gpui::Div {
    div()
        .text_size(px(10.5))
        .text_color(rgb(if dim {
            theme::p().text_dim
        } else {
            theme::p().text_faint
        }))
        .child(text.into())
}

/// The caption inspector (`InspectorView.captionSection`,
/// `InspectorView.swift:120–275`): the picked caption's words to retype, the
/// style every caption shares, its shadow and where it sits. Shown when the
/// caption track exists and the track header was clicked or captions are
/// picked.
fn caption_body(
    captions: &CaptionsView,
    project_size: (u32, u32),
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let style = &captions.style;
    let width = f64::from(project_size.0);
    let height = f64::from(project_size.1);
    let picked: Vec<&CaptionBlockView> = captions
        .blocks
        .iter()
        .filter(|b| ui.caption_selection.iter().any(|id| id == &b.id))
        .collect();
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .px(px(14.0))
        .pt(px(4.0))
        .pb(px(18.0));

    // CAPTION: the picked caption's words, retyped in place. The section
    // folds like Style/Shadow/Transform (original `InspectorSection("Caption")`).
    if picked.len() == 1 {
        let block = picked[0];
        body = body.child(caption_section_row(
            i18n::t(Key::InspectorCaptionSectionCaption),
            "caption-section-caption",
            ui.caption_caption_open,
            false,
            CaptionSection::Caption,
            div(),
            cx,
        ));
        if ui.caption_caption_open {
            body = body
                .child(caption_text_field(&block.text, ui, cx))
                .child(caption_hint_line(i18n::t(Key::InspectorCaptionNote), false));
        }
    }

    // STYLE
    let plain = crate::actions::plain_caption_style(style);
    let reset_enabled = *style != plain;
    body = body.child(caption_section_row(
        i18n::t(Key::InspectorCaptionSectionStyle),
        "caption-section-style",
        ui.caption_style_open,
        false,
        CaptionSection::Style,
        caption_button(
            i18n::t(Key::CommonReset),
            "caption-style-reset",
            false,
            reset_enabled,
            UiAction::CaptionResetStyle,
            cx,
        ),
        cx,
    ));
    if ui.caption_style_open {
        // Font: the original `FontPicker` — a button showing the family
        // (or System) that opens the searchable font list popover. An
        // unknown family name stays shown as-is.
        let font_shown = match style.font_name.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => name.to_string(),
            None => i18n::t(Key::InspectorCaptionFontSystem).to_string(),
        };
        let font_picker_open = ui.caption_font_picker_open;
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(i18n::label_width(CAPTION_LABEL_WIDTH)))
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::p().text))
                        .truncate()
                        .child(i18n::t(Key::InspectorCaptionFont)),
                )
                .child(
                    div()
                        .id("caption-font-picker")
                        .flex_1()
                        .min_w_0()
                        .h(px(28.0))
                        .px(px(11.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme::p().field))
                        .border_1()
                        .border_color(if font_picker_open {
                            rgb(theme::p().accent)
                        } else {
                            theme::ink(theme::p().stroke_alpha)
                        })
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .relative()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(rgb(theme::p().text))
                                .child(SharedString::from(font_shown)),
                        )
                        .child(crate::icons::icon(
                            Icon::ChevronDown,
                            8.5,
                            rgb(theme::p().text_dim),
                        ))
                        .child(bounds_recorder(
                            ui.caption_field_bounds.clone(),
                            "caption-font-picker",
                        ))
                        .on_click(action_listener(cx, UiAction::CaptionFontPicker)),
                ),
        );
        // Weight: Regular / Bold (bold = None is the default Bold).
        let bold = style.is_bold();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(i18n::label_width(CAPTION_LABEL_WIDTH)))
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::p().text))
                        .truncate()
                        .child(i18n::t(Key::InspectorCaptionWeight)),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .gap(px(4.0))
                        .child(
                            small_button(
                                i18n::t(Key::InspectorRegular),
                                "caption-weight-regular",
                                !bold,
                                cx,
                            )
                            .flex_1()
                            .on_click(action_listener(
                                cx,
                                UiAction::CaptionStyle(CaptionStyleChange::Bold(false)),
                            )),
                        )
                        .child(
                            small_button(
                                i18n::t(Key::InspectorBold),
                                "caption-weight-bold",
                                bold,
                                cx,
                            )
                            .flex_1()
                            .on_click(action_listener(
                                cx,
                                UiAction::CaptionStyle(CaptionStyleChange::Bold(true)),
                            )),
                        ),
                ),
        );
        body = body
            .child(caption_slider_row(
                "caption-size",
                i18n::t(Key::InspectorSize),
                CaptionSlider::Size,
                style,
                width,
                height,
                ui,
                cx,
            ))
            .child(caption_slider_row(
                "caption-tracking",
                i18n::t(Key::InspectorCaptionTracking),
                CaptionSlider::Tracking,
                style,
                width,
                height,
                ui,
                cx,
            ));
        // Align: Left / Center / Right.
        let align = style.alignment();
        let mut align_button = |label: &'static str, id: &'static str, value: CaptionAlign| {
            small_button(label, id, align == value, cx)
                .flex_1()
                .on_click(action_listener(
                    cx,
                    UiAction::CaptionStyle(CaptionStyleChange::Align(value)),
                ))
        };
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(i18n::label_width(CAPTION_LABEL_WIDTH)))
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::p().text))
                        .truncate()
                        .child(i18n::t(Key::InspectorCaptionAlign)),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .gap(px(4.0))
                        .child(align_button(
                            i18n::t(Key::InspectorCaptionLeft),
                            "caption-align-left",
                            CaptionAlign::Left,
                        ))
                        .child(align_button(
                            i18n::t(Key::InspectorCaptionCenter),
                            "caption-align-center",
                            CaptionAlign::Center,
                        ))
                        .child(align_button(
                            i18n::t(Key::InspectorCaptionRight),
                            "caption-align-right",
                            CaptionAlign::Right,
                        )),
                ),
        );
        // Words: Together / As said (+ the help line).
        let reveals = style.reveals();
        body = body
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(i18n::label_width(CAPTION_LABEL_WIDTH)))
                            .flex_none()
                            .text_size(px(11.0))
                            .text_color(rgb(theme::p().text))
                            .truncate()
                            .child(i18n::t(Key::InspectorCaptionWords)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .gap(px(4.0))
                            .child(
                                small_button(
                                    i18n::t(Key::InspectorCaptionWordsTogether),
                                    "caption-words-together",
                                    !reveals,
                                    cx,
                                )
                                .flex_1()
                                .on_click(action_listener(
                                    cx,
                                    UiAction::CaptionStyle(CaptionStyleChange::Reveal(false)),
                                )),
                            )
                            .child(
                                small_button(
                                    i18n::t(Key::InspectorCaptionWordsAsSaid),
                                    "caption-words-as-said",
                                    reveals,
                                    cx,
                                )
                                .flex_1()
                                .on_click(action_listener(
                                    cx,
                                    UiAction::CaptionStyle(CaptionStyleChange::Reveal(true)),
                                )),
                            ),
                    ),
            )
            .child(caption_hint_line(
                i18n::t(Key::InspectorCaptionWordsHelp),
                false,
            ))
            .child(caption_color_row(
                i18n::t(Key::InspectorCaptionText),
                "caption-text-color",
                "caption-text-color-field",
                "caption-text-color-apply",
                CaptionColorTarget::Text,
                style.text_color,
                None,
                None,
                ui,
                cx,
            ))
            .child(caption_color_row(
                i18n::t(Key::InspectorCaptionHighlight),
                "caption-highlight-color",
                "caption-highlight-color-field",
                "caption-highlight-color-apply",
                CaptionColorTarget::Highlight,
                style.highlight_color,
                Some(style.highlight),
                Some(CaptionStyleChange::Highlight(!style.highlight)),
                ui,
                cx,
            ))
            .child(caption_color_row(
                i18n::t(Key::InspectorOutline),
                "caption-outline-color",
                "caption-outline-color-field",
                "caption-outline-color-apply",
                CaptionColorTarget::Outline,
                style.outline_color,
                Some(style.outline),
                Some(CaptionStyleChange::Outline(!style.outline)),
                ui,
                cx,
            ));
        // Status and transcription notes (provider text stays as sent).
        match &captions.status {
            CaptionStatusView::Listening { .. } => {
                body = body.child(caption_hint_line(
                    i18n::t(Key::CaptionStatusListening),
                    false,
                ));
            }
            CaptionStatusView::Unavailable { reason } => {
                body = body.child(caption_hint_line(
                    crate::tf!(i18n::t(Key::CaptionStatusUnavailable), reason),
                    true,
                ));
            }
            CaptionStatusView::Error { reason } => {
                body = body.child(caption_hint_line(
                    crate::tf!(i18n::t(Key::CaptionStatusError), reason),
                    true,
                ));
            }
            CaptionStatusView::NoSpeech => {
                body = body.child(caption_hint_line(
                    i18n::t(Key::CaptionStatusNoSpeech),
                    false,
                ));
            }
            CaptionStatusView::Ready | CaptionStatusView::Off => {}
        }
        if !captions.notes.is_empty() {
            body = body.child(caption_hint_line(i18n::t(Key::CaptionNotesLabel), false));
            for note in &captions.notes {
                body = body.child(caption_hint_line(note.clone(), true));
            }
        }
    }

    // SHADOW: folded by default, marked while the shadow is on (the eye
    // beside the title toggles it; Reset removes it).
    let shadow = style.shadow.clone().unwrap_or(TextShadow {
        on: false,
        ..TextShadow::default()
    });
    let shadow_eye = widgets::icon_button(
        if shadow.on { Icon::Eye } else { Icon::EyeSlash },
        16.0,
        true,
    )
    .id("caption-shadow-eye")
    .on_click(action_listener(
        cx,
        UiAction::CaptionStyle(CaptionStyleChange::ShadowToggle),
    ));
    body = body.child(caption_section_row(
        i18n::t(Key::InspectorCaptionSectionShadow),
        "caption-section-shadow",
        ui.caption_shadow_open,
        style.shows_shadow(),
        CaptionSection::Shadow,
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(caption_button(
                i18n::t(Key::CommonReset),
                "caption-shadow-reset",
                false,
                style.shadow.is_some(),
                UiAction::CaptionShadowReset,
                cx,
            ))
            .child(shadow_eye),
        cx,
    ));
    if ui.caption_shadow_open {
        let mut rows = div().flex().flex_col().gap(px(8.0));
        if !shadow.on {
            rows = rows.opacity(0.5);
        }
        rows = rows
            .child(caption_color_row(
                i18n::t(Key::InspectorCaptionColor),
                "caption-shadow-color",
                "caption-shadow-color-field",
                "caption-shadow-color-apply",
                CaptionColorTarget::Shadow,
                shadow.color,
                None,
                None,
                ui,
                cx,
            ))
            .child(caption_slider_row(
                "caption-shadow-opacity",
                i18n::t(Key::InspectorOpacity),
                CaptionSlider::ShadowOpacity,
                style,
                width,
                height,
                ui,
                cx,
            ))
            .child(caption_slider_row(
                "caption-shadow-blur",
                i18n::t(Key::InspectorCaptionBlur),
                CaptionSlider::ShadowBlur,
                style,
                width,
                height,
                ui,
                cx,
            ))
            .child(caption_slider_row(
                "caption-shadow-distance",
                i18n::t(Key::InspectorCaptionDistance),
                CaptionSlider::ShadowDistance,
                style,
                width,
                height,
                ui,
                cx,
            ))
            .child(caption_slider_row(
                "caption-shadow-angle",
                i18n::t(Key::InspectorCaptionAngle),
                CaptionSlider::ShadowAngle,
                style,
                width,
                height,
                ui,
                cx,
            ))
            .child(caption_hint_line(
                i18n::t(Key::InspectorCaptionAngleHelp),
                false,
            ));
        body = body.child(rows);
    }

    // TRANSFORM: folded by default, marked while the captions are moved.
    let rest_y = CaptionStyle::default().y;
    let moved = style.x.is_some() || (style.y - rest_y).abs() > 1e-6;
    body = body.child(caption_section_row(
        i18n::t(Key::InspectorCaptionSectionTransform),
        "caption-section-transform",
        ui.caption_transform_open,
        moved,
        CaptionSection::Transform,
        caption_button(
            i18n::t(Key::CommonReset),
            "caption-transform-reset",
            false,
            moved,
            UiAction::CaptionTransformReset,
            cx,
        ),
        cx,
    ));
    if ui.caption_transform_open {
        body = body
            .child(caption_slider_row(
                "caption-x",
                i18n::t(Key::InspectorCaptionAxisX),
                CaptionSlider::X,
                style,
                width,
                height,
                ui,
                cx,
            ))
            .child(caption_slider_row(
                "caption-y",
                i18n::t(Key::InspectorCaptionAxisY),
                CaptionSlider::Y,
                style,
                width,
                height,
                ui,
                cx,
            ));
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

// ---- the panel -------------------------------------------------------------

/// The whole panel: 320 wide, panel background. The demo backend (no
/// `detail`) keeps the exact P1 readouts; the editor backend draws the
/// interactive inspector.
/// Whether the inspector shows the caption panel: the caption track exists,
/// its header was clicked or captions are picked, and no clip is picked
/// (original `showsCaptions`, `InspectorView.swift:92–94`). Shared with the
/// script snapshot's `ui.caption_inspector`.
pub fn caption_inspector_shown(
    captions: &CaptionsView,
    no_clip_selected: bool,
    ui: &UiState,
) -> bool {
    captions.present
        && (ui.captions_focused || !ui.caption_selection.is_empty())
        && no_clip_selected
}

pub fn inspector_panel(
    state: &InspectorState,
    empty: bool,
    captions: &CaptionsView,
    project_size: (u32, u32),
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let empty = empty || state.selection_empty;
    // The caption inspector shows for the caption track's header click or
    // picked captions, while no clip is picked (original `showsCaptions`,
    // `InspectorView.swift:92–94`).
    let shows_captions = caption_inspector_shown(captions, empty, ui);
    let caption_title: Option<String> = shows_captions.then(|| {
        let n = ui.caption_selection.len();
        if n > 1 {
            crate::tf!(i18n::t(Key::InspectorCaptionTitleMany), n)
        } else if n == 1 {
            i18n::t(Key::InspectorCaptionTitleOne).to_string()
        } else {
            i18n::t(Key::InspectorCaptionTitle).to_string()
        }
    });
    let mut panel = div()
        .w(px(theme::INSPECTOR_WIDTH))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme::p().panel))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header(state, empty, caption_title.as_deref()));
    if shows_captions {
        panel = panel.child(caption_body(captions, project_size, ui, cx));
    } else if empty {
        panel = panel.child(
            div()
                .flex_1()
                .px(px(16.0))
                .pt(px(8.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text_faint))
                .child(i18n::t(Key::InspectorNothingSelected)),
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
        .child(section(i18n::t(Key::InspectorSectionVideoFade), true))
        .child(fade_row(
            Icon::FadeIn,
            i18n::t(Key::InspectorFadeIn),
            state.fade_in,
            false,
            true,
        ))
        .child(fade_row(
            Icon::FadeOut,
            i18n::t(Key::InspectorFadeOut),
            state.fade_out,
            false,
            false,
        ))
        .child(section(i18n::t(Key::InspectorSectionAudioFade), true))
        .child(fade_row(
            Icon::FadeIn,
            i18n::t(Key::InspectorFadeIn),
            state.audio_fade_in,
            true,
            true,
        ))
        .child(fade_row(
            Icon::FadeOut,
            i18n::t(Key::InspectorFadeOut),
            state.audio_fade_out,
            false,
            false,
        ))
        .child(section(i18n::t(Key::InspectorSectionGrade), true))
        .child(grade_wheels(state))
        .child(widgets::grade_row(
            Icon::Sun,
            i18n::t(Key::InspectorExposure),
            &format_exposure(state.grade_exposure),
            0.5,
        ))
        .child(widgets::grade_row(
            Icon::Contrast,
            i18n::t(Key::InspectorContrast),
            "0",
            0.5,
        ))
        .child(widgets::grade_row(
            Icon::Drop,
            i18n::t(Key::InspectorSaturate),
            "0",
            0.5,
        ))
        .child(widgets::grade_row(
            Icon::Thermometer,
            i18n::t(Key::InspectorTemp),
            "0",
            0.5,
        ))
        .child(widgets::grade_row(
            Icon::Brush,
            i18n::t(Key::InspectorTint),
            "0",
            0.5,
        ))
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
            .child(section(i18n::t(Key::InspectorSectionVideoFade), true))
            .child(fade_slider_row(
                Icon::FadeIn,
                i18n::t(Key::InspectorFadeIn),
                "fade-video-in",
                SliderAction::FadeIn(FadeTarget::Video),
                fade,
                true,
                ui,
                cx,
            ))
            .child(fade_slider_row(
                Icon::FadeOut,
                i18n::t(Key::InspectorFadeOut),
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
            .child(section(i18n::t(Key::InspectorSectionAudioFade), true))
            .child(fade_slider_row(
                Icon::FadeIn,
                i18n::t(Key::InspectorFadeIn),
                "fade-audio-in",
                SliderAction::FadeIn(FadeTarget::Audio),
                fade,
                true,
                ui,
                cx,
            ))
            .child(fade_slider_row(
                Icon::FadeOut,
                i18n::t(Key::InspectorFadeOut),
                "fade-audio-out",
                SliderAction::FadeOut(FadeTarget::Audio),
                fade,
                false,
                ui,
                cx,
            ));
    }

    // GRADE
    body = body.child(section(i18n::t(Key::InspectorSectionGrade), true));
    if d.grade.can_grade {
        body = body.child(grade_wheels_interactive(d, ui, cx));
        body = body
            .child(cycle_row(
                i18n::t(Key::InspectorLook),
                &match &d.grade.look {
                    None => i18n::t(Key::InspectorNone).to_string(),
                    Some(name) => i18n::look_name(name)
                        .map(str::to_string)
                        .unwrap_or_else(|| name.clone()),
                },
                look_action(&d.grade.look, 1),
                Some(look_action(&d.grade.look, -1)),
                cx,
            ))
            .child(slider_row(
                Icon::Sun,
                i18n::t(Key::InspectorExposure),
                "grade-exposure",
                SliderAction::Grade(GradeField::Exposure),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Contrast,
                i18n::t(Key::InspectorContrast),
                "grade-contrast",
                SliderAction::Grade(GradeField::Contrast),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Drop,
                i18n::t(Key::InspectorSaturate),
                "grade-saturation",
                SliderAction::Grade(GradeField::Saturation),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Thermometer,
                i18n::t(Key::InspectorTemp),
                "grade-temp",
                SliderAction::Grade(GradeField::Temperature),
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Brush,
                i18n::t(Key::InspectorTint),
                "grade-tint",
                SliderAction::Grade(GradeField::Tint),
                d,
                ui,
                cx,
            ))
            .child(level_slider_row(
                i18n::t(Key::InspectorShadows),
                "grade-shadows-level",
                GradeField::ShadowsLevel,
                d,
                ui,
                cx,
            ))
            .child(level_slider_row(
                i18n::t(Key::InspectorMidtones),
                "grade-midtones-level",
                GradeField::MidtonesLevel,
                d,
                ui,
                cx,
            ))
            .child(level_slider_row(
                i18n::t(Key::InspectorHighlights),
                "grade-highlights-level",
                GradeField::HighlightsLevel,
                d,
                ui,
                cx,
            ));
        if d.grade.look.is_some() {
            body = body.child(slider_row_with(
                i18n::t(Key::InspectorLookAmount),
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
            i18n::t(Key::InspectorLutPlaceholder).into()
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
                        .bg(rgb(theme::p().field))
                        .border_1()
                        .border_color(if lut_focused {
                            rgb(theme::p().accent)
                        } else {
                            theme::ink(theme::p().stroke_alpha)
                        })
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(rgb(theme::p().text_dim))
                        .truncate()
                        .child(SharedString::from(lut_shown))
                        .on_click(action_listener(cx, UiAction::Focus(TextFocus::LutPath))),
                )
                .child(
                    small_button(i18n::t(Key::CommonApply), "lut-apply", false, cx).on_click(
                        action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::SetLut {
                                path: Some(lut_field_value.clone()),
                            }),
                        ),
                    ),
                )
                .child(
                    small_button(i18n::t(Key::CommonClear), "lut-clear", false, cx).on_click(
                        action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::SetLut { path: None }),
                        ),
                    ),
                ),
        );
        if let Some(error) = &ui.lut_error {
            body = body.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme::ALERT))
                    .child(SharedString::from(crate::tf!(
                        i18n::t(Key::InspectorLutError),
                        error
                    ))),
            );
        }
        if let Some(lut) = &d.lut {
            let message = if lut.ok {
                crate::tf!(i18n::t(Key::InspectorLutLoaded), lut.summary)
            } else {
                crate::tf!(i18n::t(Key::InspectorLutError), lut.summary)
            };
            body = body.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(if lut.ok {
                        theme::p().text_dim
                    } else {
                        theme::ALERT
                    }))
                    .child(SharedString::from(message)),
            );
        }
        // Grade buttons: eye, reset, copy/paste grade.
        body = body.child(
            div()
                .flex()
                .gap(px(6.0))
                .flex_wrap()
                .child(
                    small_button(
                        if d.grade.off {
                            i18n::t(Key::InspectorGradeOff)
                        } else {
                            i18n::t(Key::InspectorGradeOn)
                        },
                        "grade-eye",
                        d.grade.off,
                        cx,
                    )
                    .on_click(action_listener(
                        cx,
                        UiAction::Inspector(InspectorAction::GradeOff(!d.grade.off)),
                    )),
                )
                .child(
                    small_button(i18n::t(Key::CommonReset), "grade-reset", false, cx).on_click(
                        action_listener(cx, UiAction::Inspector(InspectorAction::ResetGrade)),
                    ),
                )
                .child(
                    small_button(i18n::t(Key::InspectorCopyGrade), "grade-copy", false, cx)
                        .on_click(action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::CopyGrade),
                        )),
                )
                .child(
                    small_button(i18n::t(Key::InspectorPasteGrade), "grade-paste", false, cx)
                        .on_click(action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::PasteGrade),
                        )),
                ),
        );
    } else {
        body = body.child(read_only_line(i18n::t(Key::InspectorSelectClip)));
    }

    // TRANSITION
    if let Some(tr) = &d.transition {
        body = body
            .child(section(i18n::t(Key::InspectorSectionTransition), true))
            .child(transition_rows(tr, cx))
            .child(slider_row(
                Icon::Curve,
                i18n::t(Key::InspectorDuration),
                "transition-duration",
                SliderAction::TransitionDuration(tr.clip_id),
                d,
                ui,
                cx,
            ));
        if tr.kind == "wipe" {
            body = body
                .child(cycle_row(
                    i18n::t(Key::InspectorDirection),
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
                    i18n::t(Key::InspectorSoftness),
                    "transition-softness",
                    SliderAction::TransitionSoftness(tr.clip_id),
                    d,
                    ui,
                    cx,
                ));
        }
        body = body.child(div().flex().gap(px(6.0)).child(
            small_button(i18n::t(Key::CommonRemove), "transition-remove", false, cx).on_click(
                action_listener(
                    cx,
                    UiAction::Inspector(InspectorAction::RemoveTransition { clip: tr.clip_id }),
                ),
            ),
        ));
    } else if d.can_add_dissolve {
        body = body
            .child(section(i18n::t(Key::InspectorSectionTransition), true))
            .child(
                div().flex().gap(px(6.0)).child(
                    small_button(
                        i18n::t(Key::InspectorAddDissolve),
                        "add-dissolve",
                        false,
                        cx,
                    )
                    .on_click(action_listener(
                        cx,
                        UiAction::Inspector(InspectorAction::AddDissolve),
                    )),
                ),
            );
    }

    // SPEED
    body = body
        .child(section(i18n::t(Key::InspectorSectionSpeed), true))
        .child(slider_row(
            Icon::Play,
            i18n::t(Key::InspectorSpeed),
            "speed-value",
            SliderAction::Speed,
            d,
            ui,
            cx,
        ));
    if let Some(ramp) = &d.ramp {
        body = body
            .child(read_only_line(&crate::tf!(
                i18n::t(Key::InspectorSpeedRamp),
                ramp.start_speed,
                ramp.end_speed,
                ramp.in_from,
                ramp.out_to
            )))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorStart),
                "ramp-start",
                SliderAction::RampStartSpeed,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorEnd),
                "ramp-end",
                SliderAction::RampEndSpeed,
                d,
                ui,
                cx,
            ));
    } else {
        body = body.child(div().flex().gap(px(6.0)).child(
            small_button(i18n::t(Key::InspectorAddSpeedRamp), "ramp-add", false, cx).on_click(
                action_listener(
                    cx,
                    UiAction::Inspector(InspectorAction::SetRamp {
                        on: true,
                        start_speed: Some(0.5),
                        end_speed: Some(2.0),
                    }),
                ),
            ),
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
            .child(section(i18n::t(Key::InspectorSectionText), true))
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
                        small_button(i18n::t(Key::CommonApply), "text-string-apply", false, cx)
                            .on_click(action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextString(
                                    if string_focused {
                                        ui.text_string.clone()
                                    } else {
                                        text.string.clone()
                                    },
                                )),
                            )),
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
                        small_button(i18n::t(Key::CommonApply), "text-font-apply", false, cx)
                            .on_click(action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextFont(
                                    if font_focused {
                                        ui.text_font.trim().to_string()
                                    } else {
                                        text.font_name.clone()
                                    },
                                )),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        small_button(
                            i18n::t(Key::InspectorRegular),
                            "text-regular",
                            !text.bold,
                            cx,
                        )
                        .on_click(action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::SetTextBold(false)),
                        )),
                    )
                    .child(
                        small_button(i18n::t(Key::InspectorBold), "text-bold", text.bold, cx)
                            .on_click(action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextBold(true)),
                            )),
                    ),
            )
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorSize),
                "text-size",
                SliderAction::TextSize,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorTrack),
                "text-tracking",
                SliderAction::TextTracking,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorPosX),
                "text-x",
                SliderAction::TextX,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorPosY),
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
                            .border_color(theme::ink(theme::p().stroke_alpha)),
                    )
                    .child(text_field_box(
                        "text-color-field",
                        color_shown,
                        color_focused,
                        TextFocus::TextColor,
                        cx,
                    ))
                    .child(
                        small_button(i18n::t(Key::CommonApply), "text-color-apply", false, cx)
                            .on_click(action_listener(
                                cx,
                                UiAction::Inspector(InspectorAction::SetTextColorHex(
                                    if color_focused {
                                        ui.text_color.trim().to_string()
                                    } else {
                                        color_to_hex(text.color)
                                    },
                                )),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        small_button(
                            i18n::t(Key::InspectorOutline),
                            "text-outline",
                            text.outline_on,
                            cx,
                        )
                        .on_click(action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::SetTextOutline(!text.outline_on)),
                        )),
                    )
                    .child(
                        small_button(
                            i18n::t(Key::InspectorShadow),
                            "text-shadow",
                            text.shadow_on,
                            cx,
                        )
                        .on_click(action_listener(
                            cx,
                            UiAction::Inspector(InspectorAction::SetTextShadow(!text.shadow_on)),
                        )),
                    ),
            );
    }

    // GEOMETRY (editable: scale, position, rotation, opacity, blend mode)
    if let Some(tf) = &d.transform {
        body = body
            .child(section(i18n::t(Key::InspectorSectionGeometry), true))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorScale),
                "transform-scale",
                SliderAction::TransformScale,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorPosX),
                "transform-x",
                SliderAction::TransformX,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorPosY),
                "transform-y",
                SliderAction::TransformY,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Play,
                i18n::t(Key::InspectorRotate),
                "transform-rotation",
                SliderAction::TransformRotation,
                d,
                ui,
                cx,
            ))
            .child(slider_row(
                Icon::Drop,
                i18n::t(Key::InspectorOpacity),
                "transform-opacity",
                SliderAction::Opacity,
                d,
                ui,
                cx,
            ))
            .child(blend_mode_row(tf, cx))
            .child(div().flex().gap(px(6.0)).child(
                small_button(i18n::t(Key::CommonReset), "transform-reset", false, cx).on_click(
                    action_listener(cx, UiAction::Inspector(InspectorAction::SetTransformReset)),
                ),
            ));
    }

    // AUDIO
    if d.audio_fade.is_some() || d.track_is_audio {
        body = body.child(section(i18n::t(Key::InspectorSectionAudio), true));
        body = body
            .child(slider_row(
                Icon::Drop,
                i18n::t(Key::InspectorGain),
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
                        .child(read_only_line(&crate::tf!(
                            i18n::t(Key::InspectorPeakRms),
                            peak_db,
                            env_db
                        ))),
                )
                .child(read_only_line(i18n::t(Key::InspectorMeterSource)));
        } else {
            body = body.child(read_only_line(i18n::t(Key::InspectorNoWaveform)));
        }
        // Track switches.
        body = body.child(
            div()
                .flex()
                .gap(px(6.0))
                .child(
                    small_button(
                        if d.track_muted {
                            i18n::t(Key::InspectorUnmute)
                        } else {
                            i18n::t(Key::InspectorMute)
                        },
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
                        if d.track_solo {
                            i18n::t(Key::InspectorUnsolo)
                        } else {
                            i18n::t(Key::InspectorSolo)
                        },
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
                        if d.locked {
                            i18n::t(Key::InspectorUnlock)
                        } else {
                            i18n::t(Key::InspectorLock)
                        },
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
                .text_color(rgb(theme::p().text_faint))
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
    cycle_row(
        i18n::t(Key::InspectorBlend),
        &tf.blend_mode,
        step(1),
        Some(step(-1)),
        cx,
    )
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
        .bg(rgb(theme::p().field))
        .border_1()
        .border_color(if focused {
            rgb(theme::p().accent)
        } else {
            theme::ink(theme::p().stroke_alpha)
        })
        .flex()
        .items_center()
        .text_size(px(10.5))
        .text_color(rgb(theme::p().text))
        .truncate()
        .child(SharedString::from(shown))
        .on_click(action_listener(cx, UiAction::Focus(focus)))
}

fn read_only_line(text: &str) -> gpui::Div {
    div()
        .text_size(px(10.5))
        .text_color(rgb(theme::p().text_dim))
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
            rgb(theme::p().text)
        } else {
            rgb(theme::p().field)
        })
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            rgb(theme::p().on_text)
        } else {
            rgb(theme::p().text)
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
            rgb(theme::p().text_faint),
        ))
        .child(widgets::section_label(title, rgb(theme::p().text_dim)))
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
                .w(px(i18n::label_width(54.0)))
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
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
        .child(crate::icons::icon(icon, 13.0, rgb(theme::p().text_dim)))
        .child(
            div()
                .w(px(i18n::fade_label_width(46.0)))
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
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
        GradeField::ShadowsLevel => i18n::t(Key::InspectorShadows),
        GradeField::MidtonesLevel => i18n::t(Key::InspectorMidtones),
        GradeField::HighlightsLevel => i18n::t(Key::InspectorHighlights),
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
            .w(px(i18n::label_width(54.0)))
            .text_size(px(11.0))
            .text_color(rgb(theme::p().text))
            .truncate()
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
            .bg(rgb(theme::p().field))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.5))
            .text_color(rgb(theme::p().text))
            .truncate()
            .child(SharedString::from(value.to_string())),
    );
    row.child(
        div().child(small_button("›", "cycle-next", false, cx).on_click(action_listener(cx, next))),
    )
}

fn transition_rows(tr: &TransitionDetail, cx: &mut Context<Workspace>) -> gpui::Div {
    let kind_label = i18n::t(match tr.kind.as_str() {
        "dipToBlack" => Key::InspectorDipToBlack,
        "wipe" => Key::InspectorWipe,
        _ => Key::InspectorDissolve,
    });
    let next_kind = match tr.kind.as_str() {
        "dissolve" => "dipToBlack",
        "dipToBlack" => "wipe",
        _ => "dissolve",
    };
    div()
        .flex()
        .gap(px(6.0))
        .items_center()
        .child(read_only_line(i18n::t(Key::InspectorKind)))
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
    i18n::t(match dir {
        "rightToLeft" => Key::InspectorDirRtl,
        "topToBottom" => Key::InspectorDirTtb,
        "bottomToTop" => Key::InspectorDirBtt,
        _ => Key::InspectorDirLtr,
    })
}

fn next_wipe_dir(dir: &str) -> &'static str {
    let index = WIPE_DIRECTIONS.iter().position(|d| *d == dir).unwrap_or(0);
    WIPE_DIRECTIONS[(index + 1) % WIPE_DIRECTIONS.len()]
}

fn eq_row(d: &InspectorDetail, cx: &mut Context<Workspace>) -> gpui::Div {
    let label = if !d.eq_on {
        i18n::t(Key::InspectorOff).to_string()
    } else {
        d.eq_preset.clone().unwrap_or_else(|| {
            crate::tf!(
                i18n::t(Key::InspectorCustomEq),
                d.eq_bass,
                d.eq_mid,
                d.eq_treble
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
                .w(px(i18n::label_width(54.0)))
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
                .child("EQ"),
        )
        .child(
            small_button(i18n::t(Key::InspectorPreset), "eq-preset", false, cx).on_click(
                action_listener(cx, UiAction::Inspector(InspectorAction::SetEqPreset(next))),
            ),
        )
        .child(read_only_line(&label))
}

// ---- static demo helpers (unchanged from P1) -------------------------------

fn header(state: &InspectorState, empty: bool, caption_title: Option<&str>) -> gpui::Div {
    let name = if let Some(title) = caption_title {
        title
    } else if empty {
        i18n::t(Key::InspectorSequence)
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
                    if caption_title.is_some() {
                        Icon::Captions
                    } else {
                        header_glyph(state, empty)
                    },
                    15.0,
                    rgb(theme::p().text_dim),
                )),
        )
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::p().text))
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
        .child(wheel(i18n::t(Key::InspectorShadows), state.wheel_shadows))
        .child(wheel(i18n::t(Key::InspectorMidtones), state.wheel_mid))
        .child(wheel(
            i18n::t(Key::InspectorHighlights),
            state.wheel_highlights,
        ))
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
                .text_color(rgb(theme::p().text_dim))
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
        (WheelKind::Shadows, i18n::t(Key::InspectorShadows)),
        (WheelKind::Midtones, i18n::t(Key::InspectorMidtones)),
        (WheelKind::Highlights, i18n::t(Key::InspectorHighlights)),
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
                        .text_color(rgb(theme::p().text_dim))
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

    // ---- caption panel (issue 35) --------------------------------------

    fn caption_style() -> editroom_project::CaptionStyle {
        editroom_project::CaptionStyle::default()
    }

    #[test]
    fn caption_sliders_round_trip_and_map_to_the_original_changes() {
        let style = caption_style();
        // Size: 28..400 logarithmic, whole points; the knob's ends hit the
        // range bounds and the middle gives the geometric mean.
        let (lo, hi) = editroom_project::CaptionStyle::SIZE_RANGE;
        assert_eq!(
            caption_slider_value(CaptionSlider::Size, 0.0, &style, 1920.0, 1080.0),
            lo
        );
        assert_eq!(
            caption_slider_value(CaptionSlider::Size, 1.0, &style, 1920.0, 1080.0),
            hi
        );
        let mid = caption_slider_value(CaptionSlider::Size, 0.5, &style, 1920.0, 1080.0);
        assert!((mid - (lo * hi).sqrt()).abs() < 1e-6);
        assert_eq!(
            caption_slider_text(CaptionSlider::Size, 0.5, &style, 1920.0, 1080.0),
            format!("{}", mid.round() as i64)
        );
        assert!(matches!(
            caption_slider_change(CaptionSlider::Size, 0.0, &style, 1920.0, 1080.0),
            CaptionStyleChange::Size(size) if (size - lo).abs() < 0.5
        ));
        // The ratio of the current 64 pt default is the model position.
        let ratio = caption_slider_ratio(CaptionSlider::Size, &style, 1920.0, 1080.0);
        assert!(
            (caption_slider_value(CaptionSlider::Size, ratio, &style, 1920.0, 1080.0) - 64.0).abs()
                < 1e-6
        );
        // Tracking: -50..100 linear; readout formats whole % and one decimal
        // only when it has one; zero maps back to None (no tracking).
        let (lo, hi) = editroom_project::CaptionStyle::TRACKING_RANGE;
        assert_eq!(
            caption_slider_text(CaptionSlider::Tracking, 1.0, &style, 1920.0, 1080.0),
            format!("{hi}%")
        );
        assert_eq!(
            caption_slider_text(CaptionSlider::Tracking, 0.0, &style, 1920.0, 1080.0),
            format!("{lo}%")
        );
        // ratio 1/3 is 0%: at the middle of -50..100 sits 25%.
        assert_eq!(
            caption_slider_text(
                CaptionSlider::Tracking,
                (0.0 - lo) / (hi - lo),
                &style,
                1920.0,
                1080.0
            ),
            "0%"
        );
        let one_third =
            caption_slider_value(CaptionSlider::Tracking, 1.0 / 3.0, &style, 1920.0, 1080.0);
        assert!(one_third.abs() < 1e-9, "{one_third}");
        let mut change = caption_slider_change(
            CaptionSlider::Tracking,
            1.0 / 3.0 + 0.01,
            &style,
            1920.0,
            1080.0,
        );
        let mut edited = style.clone();
        crate::actions::apply_caption_style_change(&mut edited, &change);
        assert!(edited.tracking.is_some());
        // A tracking that rounds to 0 clears the field.
        change = CaptionStyleChange::Tracking(Some(0.04));
        crate::actions::apply_caption_style_change(&mut edited, &change);
        assert_eq!(edited.tracking, None);
        // Shadow opacity 0..100% → opacity 0..1; blur/distance 0..60;
        // angle 0..360° where 180° is None (straight down).
        assert_eq!(
            caption_slider_text(CaptionSlider::ShadowOpacity, 1.0, &style, 1920.0, 1080.0),
            "100%"
        );
        assert!(matches!(
            caption_slider_change(CaptionSlider::ShadowOpacity, 0.5, &style, 1920.0, 1080.0),
            CaptionStyleChange::ShadowOpacity(opacity) if (opacity - 0.5).abs() < 1e-9
        ));
        assert!(matches!(
            caption_slider_change(CaptionSlider::ShadowBlur, 1.0, &style, 1920.0, 1080.0),
            CaptionStyleChange::ShadowBlur(blur) if (blur - 60.0).abs() < 1e-9
        ));
        assert!(matches!(
            caption_slider_change(CaptionSlider::ShadowDistance, 0.5, &style, 1920.0, 1080.0),
            CaptionStyleChange::ShadowDistance(distance) if (distance - 30.0).abs() < 1e-9
        ));
        assert_eq!(
            caption_slider_text(CaptionSlider::ShadowAngle, 0.5, &style, 1920.0, 1080.0),
            "180°"
        );
        assert_eq!(
            caption_slider_change(CaptionSlider::ShadowAngle, 0.5, &style, 1920.0, 1080.0),
            CaptionStyleChange::ShadowAngle(None),
            "180° is straight down (None)"
        );
        assert_eq!(
            caption_slider_change(CaptionSlider::ShadowAngle, 0.25, &style, 1920.0, 1080.0),
            CaptionStyleChange::ShadowAngle(Some(90.0))
        );
        // Shadow fields turn the shadow on when it was absent; the eye
        // toggles it and Reset removes it.
        let mut shadowed = style.clone();
        assert!(shadowed.shadow.is_none());
        crate::actions::apply_caption_style_change(
            &mut shadowed,
            &CaptionStyleChange::ShadowAngle(Some(90.0)),
        );
        let shadow = shadowed.shadow.clone().expect("shadow created");
        assert!(shadow.on);
        assert_eq!(shadow.angle, Some(90.0));
        crate::actions::apply_caption_style_change(
            &mut shadowed,
            &CaptionStyleChange::ShadowToggle,
        );
        assert!(!shadowed.shadow.as_ref().unwrap().on);
        crate::actions::apply_caption_style_change(
            &mut shadowed,
            &CaptionStyleChange::ShadowToggle,
        );
        assert!(shadowed.shows_shadow());
        crate::actions::apply_caption_style_change(&mut shadowed, &CaptionStyleChange::ShadowReset);
        assert!(shadowed.shadow.is_none());
        // Transform X/Y: pixels relative to the resting place (center at
        // 0.5; width 1920, height 1080); X at 0 px clears `x`, Y writes
        // restY + px/H clamped to 0.1..0.95.
        let (value, (x_lo, x_hi), _) =
            caption_slider_value_range(CaptionSlider::X, &style, 1920.0, 1080.0);
        assert_eq!(value, 0.0);
        assert_eq!((x_lo, x_hi), (-960.0, 960.0));
        assert_eq!(
            caption_slider_change(CaptionSlider::X, 0.5, &style, 1920.0, 1080.0),
            CaptionStyleChange::X(None),
            "0 px relative to rest clears x"
        );
        // 480 px right of center: 0.5 + 480/1920 = 0.75.
        let ratio = (480.0 - x_lo) / (x_hi - x_lo);
        let mut moved = style.clone();
        crate::actions::apply_caption_style_change(
            &mut moved,
            &caption_slider_change(CaptionSlider::X, ratio, &style, 1920.0, 1080.0),
        );
        assert!((moved.x.unwrap_or(0.0) - 0.75).abs() < 1e-6);
        // With Left alignment the resting edge is 0.07 across.
        let mut left_style = style.clone();
        left_style.align = Some(CaptionAlign::Left);
        let (value, (lo, hi), _) =
            caption_slider_value_range(CaptionSlider::X, &left_style, 1920.0, 1080.0);
        assert_eq!(value, 0.0);
        assert!((lo - (-0.07 * 1920.0)).abs() < 1e-6);
        assert!((hi - (0.93 * 1920.0)).abs() < 1e-6);
        let zero = (0.0 - lo) / (hi - lo);
        assert_eq!(
            caption_slider_change(CaptionSlider::X, zero, &left_style, 1920.0, 1080.0),
            CaptionStyleChange::X(None)
        );
        // Y: rest 0.78; range (0.1−rest)·H .. (0.95−rest)·H; the middle of
        // the range is 0.525 down.
        let (value, (y_lo, y_hi), _) =
            caption_slider_value_range(CaptionSlider::Y, &style, 1920.0, 1080.0);
        assert_eq!(value, 0.0);
        assert!((y_lo - (0.1 - 0.78) * 1080.0).abs() < 1e-6);
        assert!((y_hi - (0.95 - 0.78) * 1080.0).abs() < 1e-6);
        let mut y_edited = style.clone();
        crate::actions::apply_caption_style_change(
            &mut y_edited,
            &caption_slider_change(CaptionSlider::Y, 0.5, &style, 1920.0, 1080.0),
        );
        // The pixel value is rounded before it is written back (the
        // original's `v.rounded()`): mid-range is −275.4 px → −275 px.
        assert!(
            (y_edited.y - (0.78 - 275.0 / 1080.0)).abs() < 1e-9,
            "{}",
            y_edited.y
        );
        // Transform Reset puts x back to None and y to restY.
        crate::actions::apply_caption_style_change(
            &mut y_edited,
            &CaptionStyleChange::TransformReset,
        );
        assert_eq!(y_edited.x, None);
        assert!((y_edited.y - 0.78).abs() < 1e-9);
        // Plain style for Style › Reset keeps shadow, x and y.
        let mut decorated = style.clone();
        decorated.size = 96.0;
        decorated.reveal = Some(true);
        decorated.x = Some(0.3);
        decorated.y = 0.6;
        decorated.shadow = Some(TextShadow::default());
        let plain = crate::actions::plain_caption_style(&decorated);
        assert_eq!(plain.size, 64.0);
        assert!(!plain.reveals());
        assert_eq!(plain.x, Some(0.3));
        assert_eq!(plain.y, 0.6);
        assert_eq!(plain.shadow, decorated.shadow);
        assert_ne!(plain, decorated, "Style Reset is offered while decorated");
        assert_eq!(
            crate::actions::plain_caption_style(&plain),
            plain,
            "and not once the style is plain"
        );
        // Font: empty / "System" clears the family; other names stick.
        let mut fonted = style.clone();
        crate::actions::apply_caption_style_change(
            &mut fonted,
            &CaptionStyleChange::Font(Some("  ".into())),
        );
        assert_eq!(fonted.font_name, None);
        crate::actions::apply_caption_style_change(
            &mut fonted,
            &CaptionStyleChange::Font(Some("system".into())),
        );
        assert_eq!(fonted.font_name, None);
        crate::actions::apply_caption_style_change(
            &mut fonted,
            &CaptionStyleChange::Font(Some("Helvetica Neue".into())),
        );
        assert_eq!(fonted.font_name.as_deref(), Some("Helvetica Neue"));
        // Weight: Bold is `bold = None` (the default); Regular is
        // `Some(false)`; Align: Center is None; Reveal: Together is None.
        let mut styled = style.clone();
        assert!(styled.is_bold());
        crate::actions::apply_caption_style_change(&mut styled, &CaptionStyleChange::Bold(false));
        assert!(!styled.is_bold());
        crate::actions::apply_caption_style_change(&mut styled, &CaptionStyleChange::Bold(true));
        assert!(styled.is_bold());
        crate::actions::apply_caption_style_change(
            &mut styled,
            &CaptionStyleChange::Align(CaptionAlign::Center),
        );
        assert_eq!(styled.align, None);
        crate::actions::apply_caption_style_change(
            &mut styled,
            &CaptionStyleChange::Align(CaptionAlign::Right),
        );
        assert_eq!(styled.alignment(), CaptionAlign::Right);
        crate::actions::apply_caption_style_change(&mut styled, &CaptionStyleChange::Reveal(true));
        assert!(styled.reveals());
        crate::actions::apply_caption_style_change(&mut styled, &CaptionStyleChange::Reveal(false));
        assert!(!styled.reveals());
        // The caption slider mappings are never reached by the clip
        // slider-ratio/value functions (their units are the caption's own).
        assert_eq!(
            slider_value_text(SliderAction::Caption(CaptionSlider::Size), 0.5, &detail()),
            ""
        );
    }
    #[test]
    fn caption_text_hit_maps_clicks_through_wrap_scroll_and_utf8() {
        use crate::text_input::{TextInput, visible_line_window, wrapped_lines};
        let inner_x = CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_X;
        let inner_y = CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_Y;
        let row_mid = |row: usize| inner_y + row as f32 * CAPTION_TEXT_LINE_HEIGHT + 7.0;
        // One line: the column is the nearest character boundary by the
        // painter's conservative widths (ASCII 7.4, space 3.4).
        let input = TextInput::new("hello world");
        assert_eq!(caption_text_hit(&input, inner_x - 100.0, row_mid(0)), 0);
        assert_eq!(caption_text_hit(&input, inner_x, row_mid(0)), 0);
        assert_eq!(caption_text_hit(&input, inner_x + 5.0 * 7.4, row_mid(0)), 5);
        // A point inside the third letter rounds to its nearer boundary
        // (an exact half rounds back: 2.5 chars -> 2, 2.6 -> 3).
        assert_eq!(caption_text_hit(&input, inner_x + 2.5 * 7.4, row_mid(0)), 2);
        assert_eq!(caption_text_hit(&input, inner_x + 2.6 * 7.4, row_mid(0)), 3);
        assert_eq!(
            caption_text_hit(&input, inner_x + 500.0, row_mid(0)),
            input.text.len(),
            "past the line end lands on its end"
        );
        // Multi-byte characters: every hit is a char boundary, and a click
        // in the middle of 世 lands before or after it (wide = 12 pt).
        let wide = TextInput::new("héllo 世界");
        let after_hello = inner_x + 7.4 + 12.0 + 7.4 * 3.0 + 3.4;
        assert_eq!(wide.text, "héllo 世界");
        assert_eq!(caption_text_hit(&wide, after_hello, row_mid(0)), 7);
        let hit = caption_text_hit(&wide, after_hello + 11.0, row_mid(0));
        assert_eq!(hit, 10, "after 世");
        assert!(wide.text.is_char_boundary(hit));
        let hit = caption_text_hit(&wide, after_hello + 23.0, row_mid(0));
        assert_eq!(hit, 13, "after 界");
        assert!(wide.text.is_char_boundary(hit));
        // Wrapping: 40 ASCII characters wrap at 36 (36 * 7.4 <= 268 < 37 *
        // 7.4); the second display row holds the rest.
        let long: String = (0..40).map(|i| (b'a' + (i % 26) as u8) as char).collect();
        let mut wrapped = TextInput::new(long);
        wrapped.set_cursor(0);
        let lines = wrapped_lines(&wrapped.text, CAPTION_TEXT_WRAP_WIDTH, caption_char_width);
        assert_eq!((lines[0].0, lines[0].1), (0, 36));
        assert_eq!((lines[1].0, lines[1].1), (36, 40));
        assert_eq!(
            caption_text_hit(&wrapped, inner_x, row_mid(0)),
            0,
            "first row, start"
        );
        assert_eq!(
            caption_text_hit(&wrapped, inner_x + 2.0 * 7.4, row_mid(1)),
            38,
            "second row, column 2"
        );
        // Explicit newline: the second logical line starts on row 1.
        let mut two = TextInput::new("one\ntwo");
        two.set_cursor(0);
        assert_eq!(caption_text_hit(&two, inner_x + 3.0 * 7.4, row_mid(0)), 3);
        assert_eq!(caption_text_hit(&two, inner_x + 7.4, row_mid(1)), 5);
        // A long text scrolls to keep the cursor's line visible: only four
        // rows paint, so a click maps into that visible window and clamps to
        // its first / last row above and below.
        let long_lines = (0..10)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let scrolled = TextInput::new(long_lines);
        let lines = wrapped_lines(&scrolled.text, CAPTION_TEXT_WRAP_WIDTH, caption_char_width);
        assert_eq!(lines.len(), 10);
        let (first, last) = visible_line_window(&lines, scrolled.cursor);
        assert_eq!((first, last), (6, 10), "cursor on the last line");
        assert_eq!(
            caption_text_hit(&scrolled, inner_x, row_mid(0)),
            lines[6].0,
            "top visible row is line 6"
        );
        assert_eq!(
            caption_text_hit(&scrolled, inner_x + 2.0 * 7.4, row_mid(1)),
            lines[7].0 + 2,
            "row 1 is line 7, column 2"
        );
        assert_eq!(
            caption_text_hit(&scrolled, inner_x, inner_y - 50.0),
            lines[6].0,
            "above the field clamps to the first visible row"
        );
        assert_eq!(
            caption_text_hit(&scrolled, inner_x + 2.0 * 7.4, inner_y + 500.0),
            lines[9].0 + 2,
            "below the field clamps to the last visible row"
        );
        // An empty buffer (or a trailing newline's empty line) hits its start.
        let empty = TextInput::new("");
        assert_eq!(caption_text_hit(&empty, inner_x + 10.0, row_mid(0)), 0);
        let trailing = TextInput::new("a\n");
        assert_eq!(
            caption_text_hit(&trailing, inner_x + 10.0, row_mid(1)),
            trailing.text.len()
        );
    }

    #[test]
    fn caption_text_char_and_word_hit_pick_the_character_cell_under_the_pointer() {
        use crate::text_input::TextInput;
        let inner_x = CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_X;
        let inner_y = CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_Y;
        let row_mid = |row: usize| inner_y + row as f32 * CAPTION_TEXT_LINE_HEIGHT + 7.0;
        // "hello world": ASCII 7.4, space 3.4. Cells: h 0..7.4, e 7.4..14.8,
        // "hello" 0..37.0, space 37.0..40.4, "world" 40.4..77.4.
        let input = TextInput::new("hello world");
        let word = |input: &TextInput, x: f32| {
            caption_text_char_hit(input, x, row_mid(0))
                .map(|start| crate::text_input::word_range_at(&input.text, start))
        };
        assert_eq!(
            caption_text_char_hit(&input, inner_x + 10.0, row_mid(0)),
            Some(1),
            "the pointer inside e's cell names e"
        );
        assert_eq!(word(&input, inner_x + 10.0), Some((0, 5)));
        assert_eq!(
            word(&input, inner_x + 38.0),
            Some((5, 6)),
            "clicking the space selects its run"
        );
        assert_eq!(
            word(&input, inner_x + 42.0),
            Some((6, 11)),
            "clicking the left half of w still selects world"
        );
        assert_eq!(
            word(&input, inner_x + 500.0),
            Some((6, 11)),
            "past the row end clamps to the last character's word"
        );
        // CJK cells are 12 pt wide: "hi 世界!" has 世 at bytes 3..6 and 界 at
        // 6..9; a click in the first cell selects the contiguous CJK run.
        let cjk = TextInput::new("hi 世界!");
        let start = 7.4 * 2.0 + 3.4;
        let cjk_x = inner_x + start + 1.0;
        assert_eq!(caption_text_char_hit(&cjk, cjk_x, row_mid(0)), Some(3));
        assert_eq!(word(&cjk, cjk_x), Some((3, 9)));
        // An empty row has no character cell to select.
        let empty = TextInput::new("");
        assert_eq!(caption_text_char_hit(&empty, inner_x, row_mid(0)), None);
        assert_eq!(word(&empty, inner_x), None);
    }

    #[test]
    fn caption_text_hit_from_top_uses_the_unfocused_clamped_window() {
        use crate::text_input::{TextInput, wrapped_lines};
        let inner_x = CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_X;
        let inner_y = CAPTION_TEXT_BORDER + CAPTION_TEXT_PAD_Y;
        let row_mid = |row: usize| inner_y + row as f32 * CAPTION_TEXT_LINE_HEIGHT + 7.0;
        let text = "alpha beta\ngamma\ndelta\nepsilon\nzeta\neta\ntheta";
        let input = TextInput::new(text);
        let lines = wrapped_lines(&input.text, CAPTION_TEXT_WRAP_WIDTH, caption_char_width);
        assert_eq!(lines.len(), 7);
        // Focused: the cursor sits at the end after seeding, so the visible
        // window is the last four lines (3..7) and row 0 is line 3.
        assert_eq!(input.cursor, text.len());
        assert_eq!(caption_text_hit(&input, inner_x, row_mid(0)), lines[3].0);
        // Unfocused: the `.line_clamp(4)` box starts at line 0, so row 0 is
        // the start of "alpha beta" and row 1 is "gamma".
        assert_eq!(caption_text_hit_from_top(&input, inner_x, row_mid(0)), 0);
        assert_eq!(
            caption_text_hit_from_top(&input, inner_x, row_mid(1)),
            lines[1].0
        );
        // Double-click word hit on row 0 picks the "beta" cell (byte 6).
        assert_eq!(
            caption_text_char_hit_from_top(&input, inner_x + 43.0, row_mid(0)),
            Some(6)
        );
        // Focused row 0 on "epsilon" (line 3): 43 pt falls in the 'o' cell
        // (5 chars in), i.e. byte line_start + 5.
        assert_eq!(
            caption_text_char_hit(&input, inner_x + 43.0, row_mid(0)),
            Some(lines[3].0 + 5)
        );
    }

    #[test]
    fn caption_line_pieces_place_selection_and_cursor() {
        use crate::text_input::TextInput;
        // Unfocused-like: no selection, cursor at the end of "hello".
        let mut input = TextInput::new("hello");
        assert_eq!(
            caption_line_pieces(&input, 0, 5),
            vec![
                CaptionPiece::Text {
                    text: "hello".into(),
                    selected: false
                },
                CaptionPiece::Cursor
            ]
        );
        // A selection splits the line into before / selected / after runs,
        // with the cursor after the selected run (backwards selection has
        // its cursor at the anchor end).
        input.set_cursor(1);
        input.move_line_edge(false, true);
        assert_eq!(input.selection(), Some((1, 5)));
        assert_eq!(
            caption_line_pieces(&input, 0, 5),
            vec![
                CaptionPiece::Text {
                    text: "h".into(),
                    selected: false
                },
                CaptionPiece::Text {
                    text: "ello".into(),
                    selected: true
                },
                CaptionPiece::Cursor
            ]
        );
        // Cursor at the start: the bar comes before the first run.
        let mut input = TextInput::new("ab");
        input.set_cursor(0);
        assert_eq!(
            caption_line_pieces(&input, 0, 2),
            vec![
                CaptionPiece::Cursor,
                CaptionPiece::Text {
                    text: "ab".into(),
                    selected: false
                }
            ]
        );
        // An empty line with the cursor on it is the cursor alone; an empty
        // line without the cursor paints nothing.
        let input = TextInput::new("a\n");
        assert_eq!(
            caption_line_pieces(&input, 2, 2),
            vec![CaptionPiece::Cursor]
        );
        let mut input = TextInput::new("a\nb");
        input.set_cursor(0);
        assert_eq!(
            caption_line_pieces(&input, 2, 3),
            vec![CaptionPiece::Text {
                text: "b".into(),
                selected: false
            }]
        );
    }

    #[test]
    fn caption_popovers_open_below_then_flip_and_clamp_inside_the_window() {
        let anchor = gpui::Bounds {
            origin: gpui::point(px(100.0), px(100.0)),
            size: gpui::size(px(150.0), px(28.0)),
        };
        // Room below: opens under the button, left-aligned.
        assert_eq!(
            popover_position(Some(anchor), (1200.0, 900.0), 260.0, 360.0),
            (100.0, 132.0)
        );
        // Near the bottom: flips above the button.
        let low = gpui::Bounds {
            origin: gpui::point(px(100.0), px(700.0)),
            size: gpui::size(px(150.0), px(28.0)),
        };
        let (_, y) = popover_position(Some(low), (1200.0, 900.0), 260.0, 360.0);
        assert_eq!(y, 700.0 - 360.0 - 4.0);
        // Near the right edge: clamps inside the window margin.
        let right = gpui::Bounds {
            origin: gpui::point(px(1100.0), px(100.0)),
            size: gpui::size(px(150.0), px(28.0)),
        };
        let (x, _) = popover_position(Some(right), (1200.0, 900.0), 260.0, 360.0);
        assert_eq!(x, 1200.0 - 260.0 - 6.0);
        // No anchor yet (the first frame): a default spot still inside.
        let (x, y) = popover_position(None, (1200.0, 900.0), 260.0, 360.0);
        assert!(x >= 6.0 && x + 260.0 <= 1200.0 - 6.0);
        assert!(y >= 6.0 && y + 360.0 <= 900.0 - 6.0);
    }
}

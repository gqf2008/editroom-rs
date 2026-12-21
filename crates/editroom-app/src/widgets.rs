//! Shared controls: icon buttons, pills, chips, sliders, hairlines, the
//! colour wheel and the text-painting helpers the canvases use. Ports of the
//! originals in Theme.swift / TimelinePanel.swift / InspectorView.swift, at
//! the mock's sizes.

use gpui::{
    App, Font, FontFallbacks, FontWeight, Hsla, PathBuilder, Pixels, Point, SharedString,
    TextAlign, Window, div, prelude::*, px, relative,
};

use crate::i18n;
use crate::{icons::Icon, theme};

// ---- text painting (for canvas callbacks) -----------------------------------

/// Shapes and paints one line of text at `origin` (top-left). The canvases
/// (ruler, clip labels) draw through here; divs use `.child()` instead. The
/// arguments mirror the original's attributed-string draw call.
#[allow(clippy::too_many_arguments)]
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
        fallbacks: mono_fallbacks(mono).or_else(ui_fallbacks),
        weight,
        ..Default::default()
    };
    let run = gpui::TextRun {
        len: text_run_len(text),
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
    if let Ok(mut lines) = lines
        && let Some(line) = lines.first_mut()
    {
        let _ = line.paint(origin, px(size * 1.2), TextAlign::Left, None, window, _cx);
    }
}

/// `TextRun::len` counts UTF-8 bytes, not characters: a run whose length is
/// the character count truncates the tail of any non-ASCII string (`−3.0 dB`,
/// `· 200%`).
pub fn text_run_len(text: &str) -> usize {
    text.len()
}

/// Fallback families for text shaped through `paint_text`/`text_width`
/// (the styled Div API has no fallback setter, so mono Divs rely on
/// `theme::MONO` naming a family the platform has).
pub fn mono_fallbacks(mono: bool) -> Option<FontFallbacks> {
    if mono {
        Some(FontFallbacks::from_fonts(
            theme::MONO_FALLBACKS
                .iter()
                .map(|name| (*name).to_string())
                .collect(),
        ))
    } else {
        ui_fallbacks()
    }
}

/// CJK font fallbacks for the active language (`i18n::fallback_families`):
/// PingFang SC/TC or Hiragino Sans first, so a Japanese/Traditional UI uses
/// the region's glyph forms even when the OS preferred language differs.
pub fn ui_fallbacks() -> Option<FontFallbacks> {
    let families = i18n::fallback_families(i18n::current());
    if families.is_empty() {
        None
    } else {
        Some(FontFallbacks::from_fonts(
            families.iter().map(|name| (*name).to_string()).collect(),
        ))
    }
}

/// The root UI font: the system UI family with the active language's CJK
/// fallbacks attached (GPUI's styled Div API has no fallback setter, so the
/// root sets the whole `Font`).
pub fn ui_font() -> Font {
    Font {
        family: SharedString::from(theme::SANS),
        fallbacks: ui_fallbacks(),
        ..Default::default()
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

/// The 1pt separator (`Hairline`: `Theme.stroke`, white ink at
/// `strokeAlpha`; the solid `#1F1F1F` variant is only the title bar's bottom
/// edge, drawn by `content::title_bar`).
pub fn hairline() -> gpui::Div {
    div()
        .h(px(1.0))
        .w_full()
        .bg(theme::ink(theme::p().stroke_alpha))
}

/// Vertical hairline (`Hairline(vertical: true)`).
pub fn hairline_v() -> gpui::Div {
    div()
        .w(px(1.0))
        .h_full()
        .bg(theme::ink(theme::p().stroke_alpha))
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
pub fn icon_button(icon: Icon, size: f32, enabled: bool) -> gpui::Div {
    let glyph = size * 0.46;
    let color = if enabled {
        rgb(theme::p().text_dim)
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
pub fn pill_prominent(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .h(px(28.0))
        .px(px(16.0))
        .rounded(px(14.0))
        .bg(rgb(theme::p().text))
        .text_color(rgb(theme::p().on_text))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .child(text.into())
}

/// Plain text command ("Split", "Delete", TimelinePanel.swift:172–195).
pub fn text_action(text: &'static str) -> gpui::Div {
    div()
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::p().text_dim))
        .flex()
        .items_center()
        .child(text)
}

/// Labelled on/off chip ("Strip", "Snap", "Sticky", "Skin", "Audio"): on is
/// bright type, off faint — no dots in the real app (ToggleChip). `is_audio`
/// is the audio chip's semantic flag (its off state is dimmer); the display
/// text is localized and never compared against English.
pub fn toggle_chip(text: &'static str, on: bool, is_audio: bool) -> gpui::Div {
    div()
        .h(px(24.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if on {
            rgb(theme::p().text)
        } else if is_audio {
            rgb(theme::p().text_faint).opacity(0.55)
        } else {
            rgb(theme::p().text_faint)
        })
        .child(text)
}

/// One key of the tool selector: 30×24 in the rounded tray (ToolKey).
pub fn tool_key(icon: Icon, on: bool) -> gpui::Div {
    let color = if on {
        rgb(theme::p().text)
    } else {
        rgb(theme::p().text_dim)
    };
    div()
        .w(px(30.0))
        .h(px(24.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| {
            d.bg(rgb(theme::p().raised))
                .border_1()
                .border_color(theme::ink(0.1))
        })
        .child(crate::icons::icon(icon, 12.0, color))
}

/// The little square keys in track headers (MiniKey): 20×20, field fill.
pub fn mini_key(content: MiniKeyContent) -> gpui::Div {
    let (label, icon, on) = match content {
        MiniKeyContent::Letter(l, on) => (Some(l), None, on),
        MiniKeyContent::Icon(i, on) => (None, Some(i), on),
    };
    let color = if on {
        rgb(theme::p().on_text).opacity(0.85)
    } else {
        rgb(theme::p().text_dim)
    };
    div()
        .size(px(20.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(theme::p().field))
        .when(on, |d| d.bg(rgb(theme::p().text)))
        .text_size(px(10.0))
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .children(label.map(SharedString::from))
        .children(icon.map(|i| crate::icons::icon(i, 9.5, color)))
}

/// The hover fill of the small interactive keys and buttons: ink at the
/// palette's hover alpha (the original's `Theme.hover`, used by MiniKey,
/// LetterToggle and AddTrackButton). Pair it with `.hover(widgets::hover_bg)`.
pub fn hover_bg(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    style.bg(theme::ink(theme::p().hover_alpha))
}

/// What a MiniKey shows: a letter (M, S) or a line icon (eye, lock).
pub enum MiniKeyContent {
    Letter(&'static str, bool),
    Icon(Icon, bool),
}

/// The gain pill in audio track headers ("−3.0", GainPill): a centred
/// 46×22 mono field; the editing state turns it into a border-highlighted
/// text field (`TimelinePanel.swift` `GainPill`).
pub fn gain_pill(text: &str) -> gpui::Div {
    div()
        .w(px(46.0))
        .h(px(22.0))
        .rounded(px(6.0))
        .bg(rgb(theme::p().field))
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.0))
        .font_family(theme::MONO)
        .text_color(rgb(theme::p().text_dim))
        .child(SharedString::from(text.to_string()))
}

// ---- inspector pieces ----------------------------------------------------------

/// Diameter of a colour wheel (`ColorWheel.size`, InspectorView.swift:2735).
pub const WHEEL_SIZE: f32 = 78.0;
/// Hue ring stroke width (`ColorWheel`: `strokeBorder(..., lineWidth: 3)`).
pub const WHEEL_RING: f32 = 3.0;
/// Knob diameter (`ColorWheel`: `.frame(width: 11, height: 11)`).
pub const WHEEL_KNOB: f32 = 11.0;

/// One colour wheel: a hue ring drawn as short arc segments, a dark disc, the
/// faint axis cross and the white knob (InspectorView.swift `ColorWheel`,
/// size 78, ring 3, knob 11; the hue ring is a conic gradient there, which
/// GPUI 0.3.0 has no primitive for, so it is drawn in 48 segments).
pub fn color_wheel(knob: (f32, f32)) -> impl IntoElement {
    div()
        .size(px(WHEEL_SIZE))
        .rounded_full()
        .child(
            canvas_of(move |bounds, window, _cx| {
                let cx = f32::from(bounds.left()) + f32::from(bounds.size.width) / 2.0;
                let cy = f32::from(bounds.top()) + f32::from(bounds.size.height) / 2.0;
                let outer = WHEEL_SIZE / 2.0;
                let inner = outer - WHEEL_RING;
                // 48 segments around the ring, hue following the angle.
                let steps = 48;
                for i in 0..steps {
                    let a0 = (i as f32 / steps as f32) * std::f32::consts::TAU;
                    let a1 = ((i + 1) as f32 / steps as f32) * std::f32::consts::TAU;
                    // Resting ring opacity 0.6 (`ColorWheel`: hover ? 0.95 : 0.6).
                    let hue = gpui::hsla(a0 / std::f32::consts::TAU, 0.75, 0.62, 0.6);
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
                // The dark disc (`Circle().fill(Theme.field)`).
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
                    window.paint_path(path, rgb(theme::p().field));
                }
                // The faint axis cross: 1pt of ink at 10%, spanning the inner
                // disc (`s - 14`).
                let arm = outer - 7.0;
                let cross = theme::ink(0.1);
                window.paint_quad(gpui::fill(
                    gpui::Bounds {
                        origin: gpui::point(px(cx - arm), px(cy - 0.5)),
                        size: gpui::size(px(arm * 2.0), px(1.0)),
                    },
                    cross,
                ));
                window.paint_quad(gpui::fill(
                    gpui::Bounds {
                        origin: gpui::point(px(cx - 0.5), px(cy - arm)),
                        size: gpui::size(px(1.0), px(arm * 2.0)),
                    },
                    cross,
                ));
                // The knob: white fill with a 1pt black half-opacity border,
                // travelling over `s/2 - 8` = 31pt (`ColorWheel`).
                let travel = outer - 8.0;
                let kx = cx + (knob.0 - 0.5) * 2.0 * travel;
                let ky = cy + (knob.1 - 0.5) * 2.0 * travel;
                let mut disc = |radius: f32, color: Hsla| {
                    let mut b = PathBuilder::fill();
                    b.move_to(gpui::point(px(kx + radius), px(ky)));
                    b.arc_to(
                        gpui::point(px(radius), px(radius)),
                        px(0.0),
                        false,
                        false,
                        gpui::point(px(kx - radius), px(ky)),
                    );
                    b.arc_to(
                        gpui::point(px(radius), px(radius)),
                        px(0.0),
                        false,
                        false,
                        gpui::point(px(kx + radius), px(ky)),
                    );
                    b.close();
                    if let Ok(path) = b.build() {
                        window.paint_path(path, color);
                    }
                };
                disc(WHEEL_KNOB / 2.0 + 0.5, gpui::black().opacity(0.5));
                disc(WHEEL_KNOB / 2.0, gpui::white());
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
            rgb(theme::p().meter_low)
        } else {
            rgb(theme::p().well)
        }));
    }
    col
}

/// The vertical hairline meter in audio track headers (TimelinePanel
/// `TrackHeader`: `LevelMeter(...).frame(width: 6)`).
pub fn header_meter(on: usize, total: usize) -> impl IntoElement {
    let mut col = div()
        .w(px(6.0))
        .flex()
        .flex_col()
        .flex_col_reverse()
        .gap(px(1.0));
    for i in 0..total {
        col = col.child(div().h(px(2.0)).w_full().rounded(px(1.0)).bg(if i < on {
            rgb(theme::p().meter_low)
        } else {
            rgb(theme::p().well)
        }));
    }
    col
}

/// The dark mono value box the inspector rows end with ("0.00s", "+0.00").
pub fn value_box(text: &str, width: f32) -> impl IntoElement {
    div()
        .w(px(width))
        .h(px(22.0))
        .rounded(px(6.0))
        .bg(rgb(theme::p().field))
        .border_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.0))
        .font_family(theme::MONO)
        .text_color(rgb(theme::p().text))
        .child(SharedString::from(text.to_string()))
}

/// The curve dropdown that ends a fade row: the curve glyph and a chevron.
/// `rising` picks the fade-in (rising) or fade-out (falling) curve glyph;
/// the curve is accent-coloured only while the fade is actually set.
pub fn curve_box(accent: bool, rising: bool) -> impl IntoElement {
    let glyph = if accent {
        rgb(theme::p().accent)
    } else {
        rgb(theme::p().text_dim)
    };
    let icon = if rising { Icon::Curve } else { Icon::CurveDown };
    div()
        .w(px(theme::CURVE_BOX_WIDTH))
        .h(px(22.0))
        .rounded(px(6.0))
        .bg(rgb(theme::p().field))
        .border_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .child(crate::icons::icon(icon, 12.0, glyph))
        .child(crate::icons::icon(
            Icon::ChevronDown,
            8.0,
            rgb(theme::p().text_faint),
        ))
}

/// A thin slider: the 1.5pt track, the filled part and the white dot.
pub fn slider(needle: f32) -> impl IntoElement {
    div()
        .flex_1()
        .h(px(22.0))
        .relative()
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(10.0))
                .w_full()
                .h(px(1.5))
                .rounded(px(1.0))
                .bg(rgb(theme::p().well)),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(10.0))
                .w(relative(needle.clamp(0.0, 1.0)))
                .h(px(1.5))
                .rounded(px(1.0))
                .bg(rgb(theme::p().text_dim)),
        )
        .child(
            div()
                .absolute()
                .left(relative(needle.clamp(0.0, 1.0)))
                .top(px(5.0))
                .size(px(12.0))
                .rounded_full()
                .bg(rgb(theme::p().text)),
        )
}

/// One fade row: the arrow glyph, the label, the slider, the seconds box and
/// the curve dropdown (the real screenshot's VIDEO FADE / AUDIO FADE rows).
pub fn fade_row(
    icon: Icon,
    label: &'static str,
    seconds: f32,
    needle: f32,
    accent_curve: bool,
    rising: bool,
) -> impl IntoElement {
    div()
        .h(px(theme::FADE_ROW_HEIGHT))
        .gap(px(8.0))
        .flex()
        .items_center()
        .child(crate::icons::icon(icon, 13.0, rgb(theme::p().text_dim)))
        .child(
            div()
                .w(px(i18n::fade_label_width(52.0)))
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text))
                .child(label),
        )
        .child(slider(needle))
        .child(value_box(&format!("{seconds:.2}s"), theme::VALUE_BOX_WIDTH))
        .child(curve_box(accent_curve, rising))
}

/// One grade row: the glyph, the label, the slider and the value box.
pub fn grade_row(icon: Icon, label: &'static str, value: &str, needle: f32) -> impl IntoElement {
    div()
        .h(px(theme::FADE_ROW_HEIGHT))
        .gap(px(8.0))
        .flex()
        .items_center()
        .child(crate::icons::icon(icon, 13.0, rgb(theme::p().text_dim)))
        .child(
            div()
                .w(px(i18n::label_width(52.0)))
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text))
                .child(label),
        )
        .child(slider(needle))
        .child(value_box(value, 56.0))
}

/// One library grid tile: the 16:9 thumbnail with the duration badge inside
/// its bottom-right corner, the name below (real screenshot).
pub fn grid_tile(
    thumb: Option<std::sync::Arc<gpui::RenderImage>>,
    name: &str,
    duration: f64,
    dimensions: Option<&str>,
) -> gpui::Div {
    let mut tile = div()
        .w(px(theme::GRID_TILE_WIDTH))
        .h(px(theme::GRID_TILE_HEIGHT))
        .rounded(px(8.0))
        .overflow_hidden()
        .relative()
        .bg(rgb(theme::p().field));
    if let Some(image) = thumb {
        tile = tile.child(
            gpui::img(image)
                .w_full()
                .h_full()
                .object_fit(gpui::ObjectFit::Cover),
        );
    }
    tile = tile.child(
        div()
            .absolute()
            .right(px(5.0))
            .bottom(px(5.0))
            .h(px(15.0))
            .px(px(4.0))
            .rounded(px(4.0))
            .bg(gpui::black().opacity(0.62))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9.5))
            .font_family(theme::MONO)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::p().text))
            .child(SharedString::from(crate::timeline::geometry::short_time(
                duration,
            ))),
    );
    div()
        .w(px(theme::GRID_TILE_WIDTH))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(tile)
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text))
                .truncate()
                .child(SharedString::from(name.to_string())),
        )
        .when_some(dimensions, |tile, dims| {
            tile.child(
                div()
                    .text_size(px(9.5))
                    .font_family(theme::MONO)
                    .text_color(rgb(theme::p().text_faint))
                    .child(SharedString::from(dims.to_string())),
            )
        })
}

/// The search field at the top of the library (mock `.search`).
pub fn search_field(text: &str) -> gpui::Div {
    div()
        .h(px(30.0))
        .rounded(px(8.0))
        .bg(rgb(theme::p().field))
        .border_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .text_size(px(12.0))
        .text_color(rgb(theme::p().text_faint))
        .child(crate::icons::icon(
            Icon::Search,
            12.0,
            rgb(theme::p().text_faint),
        ))
        .child(SharedString::from(text.to_string()))
}

/// A transparent canvas that records its laid-out bounds (window
/// coordinates) into `slot`: popup cards use it so a click inside them can
/// be told from a click elsewhere.
pub fn bounds_slot(
    slot: std::sync::Arc<std::sync::Mutex<Option<gpui::Bounds<Pixels>>>>,
) -> impl IntoElement {
    canvas_of(move |bounds, _window, _cx| {
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(bounds);
        }
    })
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Helper: a canvas whose paint closure has window access, sized by the
/// parent (the caller styles the returned element).
pub fn canvas_of(
    paint: impl 'static + FnOnce(gpui::Bounds<Pixels>, &mut Window, &mut App),
) -> gpui::Canvas<()> {
    gpui::canvas(|_b, _w, _c| (), move |b, (), w, cx| paint(b, w, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_run_len_counts_utf8_bytes_not_chars() {
        // GPUI's TextRun::len is documented as a number of UTF-8 bytes.
        assert_eq!(text_run_len("abc"), 3);
        // U+2212 MINUS SIGN is 3 bytes; the string is 7 chars / 9 bytes.
        assert_eq!(text_run_len("\u{2212}3.0 dB"), 9);
        assert_eq!("\u{2212}3.0 dB".chars().count(), 7);
        // U+00B7 MIDDLE DOT is 2 bytes; 6 chars / 7 bytes.
        assert_eq!(text_run_len("\u{00B7} 200%"), 7);
        assert_eq!("\u{00B7} 200%".chars().count(), 6);
    }

    #[test]
    fn wheel_metrics_match_the_original_color_wheel() {
        // InspectorView.swift ColorWheel: size 78, ring lineWidth 3, knob 11.
        assert_eq!(WHEEL_SIZE, 78.0);
        assert_eq!(WHEEL_RING, 3.0);
        assert_eq!(WHEEL_KNOB, 11.0);
    }
}

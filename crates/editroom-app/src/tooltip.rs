//! Reusable hover tooltips for the shell's small controls, on top of GPUI's
//! built-in tooltip host (`StatefulInteractiveElement::tooltip`).
//!
//! The host already provides what a tooltip needs, so the shell only adds the
//! look and the shared delay (no second overlay implementation):
//!
//! - **hover delay**: [`TOOLTIP_SHOW_DELAY`] via `tooltip_show_delay`;
//! - **edge avoidance**: `Window::prepaint_tooltip` places the card beside
//!   the pointer and flips it left/above when it would cross the window's
//!   right or bottom edge;
//! - **no hit-test change**: the tooltip is painted by the window after the
//!   element tree, not inserted as a child overlay, and nothing here calls
//!   `.occlude()` / `.occlude_mouse()`. Adding a tooltip to a control leaves
//!   its hitbox and the root/child mouse dispatch order untouched (the Wave
//!   6 hit-test trap).
//!
//! Callers pass localized text (`i18n::t`, `crate::tf!`), never a hard-coded
//! string, so every tooltip is in the current UI language.

use std::time::Duration;

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::theme;

/// How long the pointer must rest on a control before its tooltip shows
/// (GPUI's own default, pinned explicitly so the behaviour is ours).
pub const TOOLTIP_SHOW_DELAY: Duration = Duration::from_millis(500);
/// The tooltip card never grows wider than this; longer text wraps.
pub const TOOLTIP_MAX_WIDTH: f32 = 260.0;
/// The tooltip's font size (the shell's small-label size).
pub const TOOLTIP_FONT_SIZE: f32 = 11.0;

/// The tooltip card: a small rounded raised panel in the active theme.
pub struct TooltipView {
    text: SharedString,
}

impl TooltipView {
    pub fn new(text: impl Into<SharedString>) -> Self {
        TooltipView { text: text.into() }
    }
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(TOOLTIP_MAX_WIDTH))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(crate::theme::c(theme::p().raised))
            .border_1()
            .border_color(crate::theme::ink(theme::p().stroke_alpha))
            .text_size(px(TOOLTIP_FONT_SIZE))
            .text_color(crate::theme::c(theme::p().text))
            .font(crate::widgets::ui_font())
            .child(self.text.clone())
    }
}

/// Builds the tooltip view for a control's localized text.
pub fn tooltip_view(text: impl Into<SharedString>, cx: &mut App) -> AnyView {
    cx.new(|_| TooltipView::new(text)).into()
}

/// Attaches `text` as the hover tooltip of an interactive element: GPUI's
/// own host with the shared delay. No extra hitbox or occluder is created.
pub fn with_tooltip<E: StatefulInteractiveElement>(element: E, text: impl Into<SharedString>) -> E {
    let text: SharedString = text.into();
    element
        .tooltip_show_delay(TOOLTIP_SHOW_DELAY)
        .tooltip(move |_window, cx| tooltip_view(text.clone(), cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, Key, Lang};

    /// The delay is the explicit shared constant (not relying on a GPUI
    /// default that could change): 500 ms.
    #[test]
    fn tooltip_show_delay_is_the_shared_constant() {
        assert_eq!(TOOLTIP_SHOW_DELAY, Duration::from_millis(500));
    }

    /// The wired tooltip texts exist in all four languages (and differ where
    /// the languages differ): the helper takes localized text, never a
    /// literal baked into `tooltip.rs`.
    #[test]
    fn tooltip_texts_are_localized_in_every_language() {
        for lang in Lang::ALL {
            for key in [
                Key::TooltipHide,
                Key::TooltipShow,
                Key::TooltipUnlock,
                Key::TooltipViewerZoom,
                Key::TabMoreTabsOne,
                Key::TabMoreTabsOther,
                Key::InspectorMute,
                Key::InspectorSolo,
                Key::InspectorLock,
            ] {
                assert!(!i18n::tr(lang, key).is_empty(), "{key:?} in {lang:?}");
            }
        }
        assert_ne!(
            i18n::tr(Lang::En, Key::TooltipViewerZoom),
            i18n::tr(Lang::Ja, Key::TooltipViewerZoom)
        );
    }

    /// Source guard for the hit-test rule: the tooltip mechanism is GPUI's
    /// built-in host (no overlay child, no occluder). `.occlude()` on the
    /// wired controls would stop the root's mouse handlers, so none is used
    /// there either.
    #[test]
    fn tooltip_mechanism_adds_no_occluder() {
        let own = include_str!("tooltip.rs");
        let code: String = own
            .split("#[cfg(test)]")
            .next()
            .unwrap_or(own)
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.contains(".occlude(") && !code.contains(".occlude_mouse("),
            "tooltips must not occlude"
        );
        assert!(code.contains(".tooltip("), "uses GPUI's tooltip host");
        assert!(
            code.contains(".tooltip_show_delay("),
            "sets the shared show delay"
        );
        let track_header = include_str!("timeline/track_header.rs");
        assert!(
            !has_occluder(track_header),
            "track header controls must keep their hitboxes"
        );
        let preview = include_str!("preview.rs");
        assert!(!has_occluder(preview));
        let content = include_str!("content.rs");
        let title_bar = function_body(content, "fn title_bar(");
        assert!(!has_occluder(title_bar));
    }

    fn has_occluder(source: &str) -> bool {
        source.contains(".occlude(") || source.contains(".occlude_mouse(")
    }

    fn function_body<'a>(source: &'a str, start_at: &str) -> &'a str {
        let start = source.find(start_at).expect("function");
        let rest = &source[start..];
        let end = rest[1..].find("\nfn ").map(|i| i + 2).unwrap_or(rest.len());
        &rest[..end.min(rest.len())]
    }
}

//! The Media panel (port of LibraryView's structure at the mock's sizes):
//! header with the MEDIA label and its three add/import keys, the search
//! field, and one row per item — thumb, name, `时长 · 分辨率`.

use gpui::{SharedString, TextAlign, div, img, prelude::*, px, relative};

use crate::icons::Icon;
use crate::theme;
use crate::view_model::LibraryItemView;
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// The whole panel: 252 wide, panel background, hairline on its right.
pub fn library_panel(items: &[LibraryItemView], search: &str) -> gpui::Div {
    let mut panel = div()
        .flex_shrink_0()
        .w(px(theme::LIBRARY_WIDTH))
        .h_full()
        .bg(rgb(theme::DARK.panel))
        .border_r_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .flex()
        .flex_col()
        .px(px(12.0))
        .pt(px(14.0))
        .gap(px(12.0))
        .overflow_hidden();

    panel = panel.child(library_header());
    if items.is_empty() {
        panel = panel.child(widgets::search_field("Search"));
        panel = panel.child(
            div()
                .mt(px(16.0))
                .w_full()
                .text_align(TextAlign::Center)
                .text_size(px(11.5))
                .text_color(rgb(theme::DARK.text_faint))
                .child("Imported media\nappears here"),
        );
    } else {
        panel = panel.child(widgets::search_field(if search.is_empty() {
            "Search"
        } else {
            search
        }));
        let mut list = div().flex().flex_col().gap(px(6.0));
        for item in items {
            list = list.child(library_item(item));
        }
        panel = panel.child(list);
    }
    panel
}

/// The 44px head: MEDIA + Aa / solid / import keys (LibraryView.swift:80–102).
fn library_header() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .h(px(theme::TOOLBAR_HEIGHT))
        .mb(px(-6.0))
        .pl(px(4.0))
        .gap(px(6.0))
        .child(section_label())
        .child(div().flex_1())
        .child(media_add_text())
        .child(
            div()
                .size(px(26.0))
                .rounded(px(7.0))
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(17.0)).h(px(13.0)).child(crate::icons::icon(
                    Icon::Solid,
                    13.0,
                    rgb(theme::DARK.text_dim),
                ))),
        )
        .child(widgets::icon_button(Icon::Import, 26.0, true))
}

fn section_label() -> impl IntoElement {
    div()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::DARK.text_dim))
        .child(SharedString::from(theme::label_tracked("MEDIA")))
}

/// The "Aa" key: text, like the mock's little glyph.
fn media_add_text() -> impl IntoElement {
    div()
        .size(px(26.0))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::DARK.text_dim))
        .child("Aa")
}

/// One library row: thumb 72×41, name, mono meta; the picked row gets the
/// white 1.5px inset edge (mock `.item.sel`).
fn library_item(item: &LibraryItemView) -> gpui::Div {
    let selected = item.selected;
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .p(px(5.0))
        .rounded(px(9.0))
        .when(selected, |d| {
            d.border_1().border_color(rgb(theme::DARK.text))
        });

    // The thumbnail: a real image for footage, the waveform glyph for audio,
    // with the white scrub line across the picked item.
    let mut thumb = div()
        .w(px(72.0))
        .h(px(41.0))
        .flex_none()
        .rounded(px(5.0))
        .overflow_hidden()
        .relative();
    if let Some(image) = item.thumb.clone() {
        thumb = thumb.child(
            img(image)
                .w_full()
                .h_full()
                .object_fit(gpui::ObjectFit::Cover),
        );
    }
    if let Some(scrub) = item.scrub {
        thumb = thumb.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(1.5))
                .bg(rgb(0xFFFFFF))
                .left(relative(scrub.clamp(0.0, 1.0))),
        );
    }
    row = row.child(thumb);

    let meta = if item.audio_only {
        format!(
            "{} · Audio",
            crate::timeline::geometry::short_time(item.duration)
        )
    } else {
        format!(
            "{} · {}×{}",
            crate::timeline::geometry::short_time(item.duration),
            item.width,
            item.height
        )
    };
    row = row.child(
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .min_w_0()
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::DARK.text))
                    .truncate()
                    .child(SharedString::from(item.name.clone())),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .font_family(theme::MONO)
                    .text_color(rgb(theme::DARK.text_faint))
                    .child(SharedString::from(meta)),
            ),
    );
    row
}

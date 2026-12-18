//! The Media panel (the real screenshot): a MEDIA header with the title /
//! solid / import keys, the search field, and a two-column grid of tiles —
//! a 16:9 thumbnail with the duration badge inside, the name below.

use gpui::{SharedString, div, prelude::*, px};

use crate::icons::Icon;
use crate::theme;
use crate::view_model::LibraryItemView;
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// The whole panel: `width` wide (the root passes `ui.library_width`, which
/// starts at the original's 252 pt and drags between 190 and 440), panel
/// background. The 1pt separator on its right is the root's splitter; the
/// panel carries no border of its own (no double line).
pub fn library_panel(items: &[LibraryItemView], search: &str, width: f32) -> gpui::Div {
    let mut panel = div()
        .flex_shrink_0()
        .w(px(width))
        .h_full()
        .bg(rgb(theme::DARK.panel))
        .flex()
        .flex_col()
        .overflow_hidden();

    panel = panel.child(library_header());
    panel = panel.child(div().px(px(12.0)).pb(px(10.0)).child(widgets::search_field(
        if search.is_empty() { "Search" } else { search },
    )));

    let mut grid = div()
        .flex_1()
        .min_h_0()
        .px(px(12.0))
        .flex()
        .flex_wrap()
        .gap(px(8.0))
        .content_start()
        .overflow_hidden();
    for item in items {
        grid = grid.child(widgets::grid_tile(
            item.thumb.clone(),
            &item.name,
            item.duration,
        ));
    }
    if items.is_empty() {
        grid = grid.child(
            div()
                .w_full()
                .mt(px(16.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::DARK.text_faint))
                .child("Imported media\nappears here"),
        );
    }
    panel.child(grid)
}

/// The 44px head: MEDIA + the title / solid / import keys
/// (LibraryView.swift:80–102).
fn library_header() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .h(px(theme::TOOLBAR_HEIGHT))
        .flex_shrink_0()
        .pl(px(16.0))
        .pr(px(12.0))
        .gap(px(6.0))
        .child(section_label())
        .child(div().flex_1())
        .child(widgets::icon_button(Icon::Text, 24.0, true))
        .child(widgets::icon_button(Icon::Solid, 24.0, true))
        .child(widgets::icon_button(Icon::Import, 24.0, true))
}

fn section_label() -> impl IntoElement {
    div()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::DARK.text_dim))
        .child(SharedString::from(theme::label_tracked("MEDIA")))
}

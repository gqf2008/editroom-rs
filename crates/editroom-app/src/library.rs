//! The Media panel (the real screenshot): a MEDIA header with the title /
//! solid / import keys, the search field, and a two-column grid of tiles —
//! a 16:9 thumbnail with the duration badge inside, the name below.
//!
//! Tiles act on the real library: a single click picks the item, a
//! double-click appends it to the timeline (V1 / A1); the header's import
//! key opens the import prompt. The search box takes keyboard focus on a
//! click.

use gpui::{Context, SharedString, div, prelude::*, px};

use crate::content::{UiAction, Workspace, action_listener};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::state::TextFocus;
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
pub fn library_panel(
    items: &[LibraryItemView],
    search: &str,
    width: f32,
    searching: bool,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let mut panel = div()
        .flex_shrink_0()
        .w(px(width))
        .h_full()
        .bg(rgb(theme::p().panel))
        .flex()
        .flex_col()
        .overflow_hidden();

    panel = panel.child(library_header(cx));
    let search_text = if searching {
        format!("{search}|")
    } else if search.is_empty() {
        i18n::t(Key::LibrarySearch).to_string()
    } else {
        search.to_string()
    };
    panel = panel.child(
        div().px(px(12.0)).pb(px(10.0)).child(
            widgets::search_field(&search_text)
                .id("library-search")
                .on_click(action_listener(cx, UiAction::Focus(TextFocus::Search))),
        ),
    );
    // A selected offline item offers the Relink entry right above the grid.
    if let Some(offline) = items.iter().find(|item| item.offline && item.selected) {
        let id = offline.id;
        panel = panel.child(
            div()
                .px(px(12.0))
                .pb(px(8.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(10.5))
                        .text_color(rgb(crate::theme::ALERT))
                        .truncate()
                        .child(SharedString::from(crate::tf!(
                            i18n::t(Key::LibraryOfflineNamed),
                            offline.name
                        ))),
                )
                .child(
                    div()
                        .id("library-relink")
                        .h(px(22.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(rgb(crate::theme::p().button))
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(rgb(crate::theme::p().text))
                        .child(i18n::t(Key::LibraryRelink))
                        .on_click(action_listener(cx, UiAction::RelinkStart(id))),
                ),
        );
    }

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
        let id = item.id;
        let click = cx.listener(
            move |this: &mut Workspace, event: &gpui::ClickEvent, window, cx| {
                if event.click_count() >= 2 {
                    this.handle_action(UiAction::AddAsset(id), window, cx);
                } else {
                    this.handle_action(UiAction::SelectAsset(id), window, cx);
                }
            },
        );
        let dimensions = if item.offline {
            Some(i18n::t(Key::LibraryOffline).to_string())
        } else if !item.audio_only && item.width > 0 && item.height > 0 {
            Some(format!("{}×{}", item.width, item.height))
        } else {
            None
        };
        grid = grid.child(
            widgets::grid_tile(
                item.thumb.clone(),
                &item.name,
                item.duration,
                dimensions.as_deref(),
            )
            .id(("tile", item.id as usize))
            .on_click(click),
        );
    }
    if items.is_empty() {
        grid = grid.child(
            div()
                .w_full()
                .mt(px(16.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text_faint))
                .child(i18n::t(Key::LibraryEmpty)),
        );
    }
    panel.child(grid)
}

/// The 44px head: MEDIA + the title / solid / import keys
/// (LibraryView.swift:80–102). The import key opens the import prompt.
fn library_header(cx: &mut Context<Workspace>) -> gpui::Div {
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
        .child(
            widgets::icon_button(Icon::Text, 24.0, true)
                .id("library-text")
                .on_click(action_listener(
                    cx,
                    UiAction::Command(library_add_command(false)),
                )),
        )
        .child(
            widgets::icon_button(Icon::Solid, 24.0, true)
                .id("library-solid")
                .on_click(action_listener(
                    cx,
                    UiAction::Command(library_add_command(true)),
                )),
        )
        .child(
            widgets::icon_button(Icon::Import, 24.0, true)
                .id("library-import")
                .on_click(action_listener(cx, UiAction::Command("importMedia"))),
        )
}

/// The command a header add key runs: the Text key adds a title at the
/// playhead, the Solid key a solid (`LibraryView.swift:95–96`,
/// `AddButton` → `model.addAtPlayhead(.text/.solid)`).
pub(crate) fn library_add_command(solid: bool) -> &'static str {
    if solid { "addSolid" } else { "addText" }
}

fn section_label() -> impl IntoElement {
    div()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::p().text_dim))
        .child(SharedString::from(theme::label_tracked(i18n::t(
            Key::LibraryMedia,
        ))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_add_keys_target_the_shared_add_commands() {
        assert_eq!(library_add_command(false), "addText");
        assert_eq!(library_add_command(true), "addSolid");
        for id in [library_add_command(false), library_add_command(true)] {
            assert!(
                editroom_editor::commands::find(editroom_editor::CommandId(id)).is_some(),
                "{id} is in the command table"
            );
        }
    }
}

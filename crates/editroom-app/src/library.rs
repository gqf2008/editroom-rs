//! The Media panel: the MEDIA header (or the open folder's breadcrumb) with
//! the title / solid / import keys and the layout switch, the search field,
//! linked-folder rows, and the library items as thumbnails or as a list.
//!
//! Tiles and rows act on the real library: a single click picks the item, a
//! double-click appends it to the timeline (V1 / A1); right-click opens the
//! shared context menu (`context_menu.rs`) with the original's asset actions
//! (`LibraryView.swift:411–455`) and folder actions (`:623–656`). Linked
//! folders (original `MediaFolders.swift`) are shown as a folder tree: the
//! linked roots at the top, their subfolders worked out from where the
//! imported files sit, and an open folder with a back button and breadcrumb.
//! The layout is the file-based setting `app.mediaLayout` (thumbnails or
//! list), toggled from the header button and the panel's right-click menu.

use gpui::{
    App, ClickEvent, Context, MouseButton, MouseDownEvent, SharedString, Window, div, prelude::*,
    px,
};

use crate::content::{UiAction, Workspace, action_listener};
use crate::context_menu::{MenuEntry, MenuItem};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::state::{MediaLibraryLayout, TextFocus, UiState};
use crate::theme;
use crate::view_model::{FolderView, LibraryItemView, LibraryKind};
use crate::widgets;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// A tree over the backend's linked folders with the library items placed
/// by their file paths; the one constructor shared by the panel and the
/// workspace's snapshot-side helpers.
pub(crate) fn media_tree(
    folders: &[FolderView],
    items: &[LibraryItemView],
) -> editroom_project::MediaTree {
    let roots: Vec<editroom_project::Folder> = folders
        .iter()
        .map(|folder| editroom_project::Folder::new(folder.path.clone()))
        .collect();
    let mut tree = editroom_project::MediaTree::from_folders(&roots);
    tree.place_assets(items.iter().map(|item| item.path.as_str()));
    tree
}

/// Whether `item` sits directly in `folder` (`None`: the panel's top: items
/// outside every linked folder).
fn item_in_folder(
    tree: &editroom_project::MediaTree,
    item: &LibraryItemView,
    folder: Option<&str>,
) -> bool {
    let at = tree.folder_of_path(&item.path);
    match (at, folder) {
        (None, None) => true,
        (Some(at), Some(folder)) => at.trim_end_matches('/') == folder.trim_end_matches('/'),
        _ => false,
    }
}

/// Whether the library is showing search results: only when the query is
/// non-empty, never because the search box merely has keyboard focus
/// (original `LibraryView.swift:77`: `searching = !search.trimming…isEmpty`).
fn search_active(search: &str) -> bool {
    !search.trim().is_empty()
}

/// The items the panel shows for the open folder and the search box state:
/// with a query inside a folder, only items in that folder's subtree; with a
/// query at the top (or outside folders), every match; without one, the
/// open folder's direct items.
fn shown_items<'a>(
    tree: &editroom_project::MediaTree,
    items: &'a [LibraryItemView],
    folder: Option<&str>,
    searching: bool,
) -> Vec<&'a LibraryItemView> {
    if searching {
        match folder {
            Some(folder) => items
                .iter()
                .filter(|item| {
                    tree.folder_of_path(&item.path)
                        .is_some_and(|at| editroom_project::Folder::contains(folder, at))
                })
                .collect(),
            None => items.iter().collect(),
        }
    } else {
        items
            .iter()
            .filter(|item| item_in_folder(tree, item, folder))
            .collect()
    }
}

/// The right-click menu for one library item, in the original's order
/// (`LibraryView.swift:432–453`): offline items offer Locate… first; every
/// item Add to Timeline and Show in Finder; videos Match Sequence to Clip
/// (disabled when the sequence already matches); online items Reload from
/// Disk; and Delete last.
pub fn asset_menu_items(item: &LibraryItemView) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if item.offline {
        items.push(MenuItem::Entry(
            MenuEntry::new("locate", i18n::t(Key::MenuLocate))
                .action(UiAction::RelinkStart(item.id)),
        ));
        items.push(MenuItem::Separator);
    }
    items.push(MenuItem::Entry(
        MenuEntry::new("add", i18n::t(Key::MenuAddToTimeline)).action(UiAction::AddAsset(item.id)),
    ));
    if item.kind == LibraryKind::Video {
        items.push(MenuItem::Entry(
            MenuEntry::new("match", i18n::t(Key::MenuMatchSequence))
                .enabled(!item.matches_sequence)
                .action(UiAction::MatchSequence(item.id)),
        ));
    }
    items.push(MenuItem::Entry(
        MenuEntry::new("reveal", i18n::t(Key::MenuShowInFinder))
            .action(UiAction::RevealAsset(item.id)),
    ));
    if !item.offline {
        items.push(MenuItem::Entry(
            MenuEntry::new("reload", i18n::t(Key::MenuReloadFromDisk))
                .action(UiAction::ReloadAsset(item.id)),
        ));
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::Entry(
        MenuEntry::new("delete", i18n::t(Key::MenuDelete)).action(UiAction::DeleteAsset(item.id)),
    ));
    items
}

/// The right-click menu for a folder row (`LibraryView.swift:630–656`): a
/// missing linked folder offers Locate… first; every folder Open; a folder
/// that is on disk Reload Folder from Disk and Show in Finder; Delete Folder
/// last.
///
/// `linked_root`: the folder is one of the project's linked folders (only
/// those can be located again; a subfolder of a missing one has nothing to
/// re-point).
pub fn folder_menu_items(path: &str, missing: bool, linked_root: bool) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if missing && linked_root {
        items.push(MenuItem::Entry(
            MenuEntry::new("locate", i18n::t(Key::MenuLocate))
                .action(UiAction::LocateFolderStart(path.into())),
        ));
        items.push(MenuItem::Separator);
    }
    items.push(MenuItem::Entry(
        MenuEntry::new("open", i18n::t(Key::MenuOpenFolder))
            .action(UiAction::OpenFolder(path.into())),
    ));
    if !missing {
        items.push(MenuItem::Entry(
            MenuEntry::new("reload-folder", i18n::t(Key::MenuReloadFolder))
                .action(UiAction::ReloadFolder(path.into())),
        ));
        items.push(MenuItem::Entry(
            MenuEntry::new("reveal", i18n::t(Key::MenuShowInFinder))
                .action(UiAction::RevealFolder(path.into())),
        ));
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::Entry(
        MenuEntry::new("delete", i18n::t(Key::MenuDeleteFolder))
            .action(UiAction::DeleteFolder(path.into())),
    ));
    items
}

/// The panel's own right-click menu (`LibraryView.swift:241–254`): Add Text,
/// Add Solid, Import Media…, then View as ▸ Thumbnails / List with the
/// current layout checked.
pub fn panel_menu_items(layout: MediaLibraryLayout) -> Vec<MenuItem> {
    let thumbnails = MenuEntry::new("layout-thumbnails", i18n::t(Key::LibraryLayoutThumbnails))
        .checked(layout == MediaLibraryLayout::Thumbnails)
        .action(UiAction::SetMediaLayout(0));
    let list = MenuEntry::new("layout-list", i18n::t(Key::LibraryLayoutList))
        .checked(layout == MediaLibraryLayout::List)
        .action(UiAction::SetMediaLayout(1));
    vec![
        MenuItem::Entry(
            MenuEntry::new("add-text", i18n::t(Key::MenuAddText))
                .action(UiAction::Command(library_add_command(false))),
        ),
        MenuItem::Entry(
            MenuEntry::new("add-solid", i18n::t(Key::MenuAddSolid))
                .action(UiAction::Command(library_add_command(true))),
        ),
        MenuItem::Entry(
            MenuEntry::new("import", i18n::t(Key::MenuImportMedia))
                .action(UiAction::Command("importMedia")),
        ),
        MenuItem::Separator,
        MenuItem::Entry(
            MenuEntry::new("view-as", i18n::t(Key::MenuViewAs))
                .submenu(vec![MenuItem::Entry(thumbnails), MenuItem::Entry(list)]),
        ),
    ]
}

/// The whole panel: `width` wide (the root passes `ui.library_width`, which
/// starts at the original's 252 pt and drags between 190 and 440), panel
/// background. The 1pt separator on its right is the root's splitter; the
/// panel carries no border of its own (no double line).
pub fn library_panel(
    items: &[LibraryItemView],
    folders: &[FolderView],
    ui: &UiState,
    searching: bool,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let tree = media_tree(folders, items);
    let open_folder = ui
        .media_folder
        .as_deref()
        .filter(|folder| tree.exists(folder));
    let missing_root = open_folder
        .and_then(|folder| tree.root_of(folder))
        .filter(|root| {
            !folders
                .iter()
                .find(|view| view.path == root.path)
                .map(|view| !view.missing)
                .unwrap_or_else(|| ui.dir_cache.is_dir(&root.path))
        });
    // While a query is in the box: inside a folder only that folder's
    // subtree matches (original `LibraryView.swift:77–80`
    // `tree.assets(under:)`); at the top every match. Merely focusing the
    // search box is not a search: no query shows the open folder's direct
    // items and subfolders.
    let active_search = search_active(&ui.search);
    let shown_items = shown_items(&tree, items, open_folder, active_search);
    let shown_folders = if active_search {
        Vec::new()
    } else {
        tree.folders_in(open_folder)
    };

    let mut panel = div()
        .flex_shrink_0()
        .w(px(ui.library_width))
        .h_full()
        .bg(rgb(theme::p().panel))
        .flex()
        .flex_col()
        .overflow_hidden();

    panel = panel.child(library_header(&tree, open_folder, ui.media_layout, cx));

    let search_prompt = if open_folder.is_some() {
        i18n::t(Key::LibrarySearchFolder)
    } else {
        i18n::t(Key::LibrarySearch)
    };
    let search_text = if searching {
        format!("{}|", ui.search)
    } else if ui.search.is_empty() {
        search_prompt.to_string()
    } else {
        ui.search.clone()
    };
    panel = panel.child(
        div()
            .px(px(12.0))
            .pb(px(10.0))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(
                    |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
                        this.open_panel_menu_core(
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                        );
                        cx.notify();
                    },
                ),
            )
            .child(
                widgets::search_field(&search_text)
                    .id("library-search")
                    .on_click(action_listener(cx, UiAction::Focus(TextFocus::Search))),
            ),
    );

    if let Some(root) = missing_root {
        panel = panel.child(
            div()
                .mx(px(12.0))
                .mb(px(8.0))
                .px(px(9.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .bg(rgb(theme::p().raised))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::SNAP))
                        .child("!"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::p().text))
                        .child(SharedString::from(crate::tf!(
                            i18n::t(Key::LibraryFolderMissingNamed),
                            root.name()
                        ))),
                )
                .child(
                    div()
                        .id("library-folder-locate")
                        .h(px(22.0))
                        .px(px(8.0))
                        .flex_none()
                        .rounded(px(6.0))
                        .bg(rgb(theme::p().button))
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(rgb(theme::p().text))
                        .child(i18n::t(Key::MenuLocate))
                        .on_click(action_listener(
                            cx,
                            UiAction::LocateFolderStart(root.path.clone()),
                        )),
                ),
        );
    }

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
        .id("library-list")
        .flex_1()
        .min_h_0()
        .px(px(12.0))
        .overflow_hidden();
    if ui.media_layout == MediaLibraryLayout::List {
        grid = grid.flex().flex_col().gap(px(3.0));
    } else {
        grid = grid.flex().flex_wrap().gap(px(8.0)).content_start();
    }

    if ui.media_layout == MediaLibraryLayout::List {
        for folder in &shown_folders {
            grid = grid.child(folder_row(&tree, folder, folders, &ui.dir_cache, cx));
        }
        for item in &shown_items {
            grid = grid.child(asset_row(item, cx));
        }
    } else {
        for folder in &shown_folders {
            grid = grid.child(folder_tile(&tree, folder, folders, &ui.dir_cache, cx));
        }
        for item in &shown_items {
            grid = grid.child(asset_tile(item, cx));
        }
    }
    if shown_items.is_empty() && shown_folders.is_empty() {
        let message = if active_search && !ui.search.trim().is_empty() {
            crate::tf!(i18n::t(Key::LibraryNoMatch), ui.search.trim())
        } else {
            i18n::t(Key::LibraryEmpty).to_string()
        };
        grid = grid.child(
            div()
                .w_full()
                .mt(px(16.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text_faint))
                .child(SharedString::from(message)),
        );
    }
    // Right-click on the list itself opens the panel's menu; item and folder
    // rows stop the event after opening their own menu, so only the space
    // around them (empty or not) falls through to here.
    let grid = grid.on_mouse_down(
        MouseButton::Right,
        cx.listener(
            |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
                this.open_panel_menu_core(f32::from(event.position.x), f32::from(event.position.y));
                cx.notify();
            },
        ),
    );
    panel.child(grid)
}

/// The 44px head: MEDIA (or the open folder's breadcrumb) + the title /
/// solid / import keys + the layout switch (`LibraryView.swift:80–105`).
fn library_header(
    tree: &editroom_project::MediaTree,
    open_folder: Option<&str>,
    layout: MediaLibraryLayout,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let mut header = div()
        .flex()
        .items_center()
        .h(px(theme::TOOLBAR_HEIGHT))
        .flex_shrink_0()
        .pl(px(16.0))
        .pr(px(12.0))
        .gap(px(6.0))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(
                |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
                    this.open_panel_menu_core(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                    );
                    cx.notify();
                },
            ),
        );
    if let Some(folder) = open_folder {
        header = header.child(
            div()
                .id("library-folder-up")
                .w(px(20.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .text_size(px(13.0))
                .text_color(rgb(theme::p().text_dim))
                .child("‹")
                .on_click(action_listener(cx, UiAction::LibraryFolderUp)),
        );
        header = header.child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::p().text_dim))
                .truncate()
                .child(SharedString::from(theme::label_tracked(
                    &tree.name(folder).to_uppercase(),
                ))),
        );
    } else {
        header = header.child(section_label()).child(div().flex_1());
    }
    header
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
        // The layout switch: the original's View as (MediaLayout AppStorage),
        // as a file-based setting toggled here and in the panel's menu.
        .child(
            div()
                .id("library-layout")
                .h(px(22.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .text_size(px(9.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::p().text_dim))
                .child(i18n::t(match layout {
                    MediaLibraryLayout::Thumbnails => Key::LibraryLayoutList,
                    MediaLibraryLayout::List => Key::LibraryLayoutThumbnails,
                }))
                .on_click(action_listener(cx, UiAction::CycleMediaLayout)),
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

/// A folder's picture: a quiet tab + body, with a warning mark when the
/// folder is missing (`FolderPicture`, LibraryView.swift:668–686).
fn folder_art(missing: bool, size: f32) -> impl IntoElement {
    div()
        .w(px(size))
        .h(px((size * 9.0 / 16.0).round()))
        .rounded(px(5.0))
        .bg(rgb(theme::p().field))
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .when(missing, |art| {
            art.child(div().absolute().inset_0().bg(gpui::black().opacity(0.45)))
        })
        .child(
            div()
                .text_size(px(if size < 60.0 { 13.0 } else { 20.0 }))
                .text_color(rgb(if missing {
                    theme::SNAP
                } else {
                    theme::p().text_dim
                }))
                .child(if missing { "!" } else { "▸" }),
        )
}

fn folder_missing(
    tree: &editroom_project::MediaTree,
    folder: &str,
    folders: &[FolderView],
    dir_cache: &crate::folder_cache::DirCache,
) -> bool {
    if let Some(root) = tree.root_of(folder)
        && let Some(view) = folders.iter().find(|view| view.path == root.path)
    {
        return view.missing;
    }
    !dir_cache.is_dir(folder)
}

fn folder_count_text(count: usize) -> String {
    if count == 1 {
        crate::tf!(i18n::t(Key::LibraryFolderItemOne), count)
    } else {
        crate::tf!(i18n::t(Key::LibraryFolderItemOther), count)
    }
}

fn folder_click(
    cx: &mut Context<Workspace>,
    path: String,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(
        move |this: &mut Workspace, _event: &ClickEvent, window, cx| {
            this.handle_action(UiAction::OpenFolder(path.clone()), window, cx);
        },
    )
}

fn folder_right_click(
    cx: &mut Context<Workspace>,
    path: String,
    missing: bool,
    linked_root: bool,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(
        move |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
            this.open_context_menu_core(
                "folder",
                f32::from(event.position.x),
                f32::from(event.position.y),
                folder_menu_items(&path, missing, linked_root),
            );
            // Keep the grid's own right-click (panel menu) from replacing it.
            cx.stop_propagation();
            cx.notify();
        },
    )
}

/// A folder in the thumbnails layout.
fn folder_tile(
    tree: &editroom_project::MediaTree,
    folder: &str,
    folders: &[FolderView],
    dir_cache: &crate::folder_cache::DirCache,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let missing = folder_missing(tree, folder, folders, dir_cache);
    let linked_root = folders.iter().any(|view| view.path == folder);
    let count = tree.count_under(folder);
    let path = folder.to_string();
    let path2 = folder.to_string();
    div()
        .id(SharedString::from(format!("folder-tile-{folder}")))
        .w(px(theme::GRID_TILE_WIDTH))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .on_click(folder_click(cx, path))
        .on_mouse_down(
            MouseButton::Right,
            folder_right_click(cx, path2, missing, linked_root),
        )
        .child(folder_art(missing, theme::GRID_TILE_WIDTH))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::p().text))
                .truncate()
                .child(SharedString::from(tree.name(folder))),
        )
        .child(
            div()
                .text_size(px(9.5))
                .font_family(theme::MONO)
                .text_color(rgb(theme::p().text_faint))
                .child(SharedString::from(if missing {
                    i18n::t(Key::LibraryFolderMissing).to_string()
                } else {
                    folder_count_text(count)
                })),
        )
}

/// A folder in the list layout (`FolderRow`, LibraryView.swift:731–767).
fn folder_row(
    tree: &editroom_project::MediaTree,
    folder: &str,
    folders: &[FolderView],
    dir_cache: &crate::folder_cache::DirCache,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let missing = folder_missing(tree, folder, folders, dir_cache);
    let linked_root = folders.iter().any(|view| view.path == folder);
    let count = tree.count_under(folder);
    let path = folder.to_string();
    let path2 = folder.to_string();
    div()
        .id(SharedString::from(format!("folder-row-{folder}")))
        .h(px(40.0))
        .flex()
        .items_center()
        .gap(px(9.0))
        .px(px(4.0))
        .rounded(px(7.0))
        .flex_none()
        .on_click(folder_click(cx, path))
        .on_mouse_down(
            MouseButton::Right,
            folder_right_click(cx, path2, missing, linked_root),
        )
        .child(folder_art(missing, 48.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::p().text))
                        .truncate()
                        .child(SharedString::from(tree.name(folder))),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_family(theme::MONO)
                        .text_color(rgb(theme::p().text_faint))
                        .child(SharedString::from(if missing {
                            i18n::t(Key::LibraryFolderMissing).to_string()
                        } else {
                            folder_count_text(count)
                        })),
                ),
        )
}

fn asset_detail(item: &LibraryItemView) -> String {
    let duration = crate::timeline::geometry::short_time(item.duration);
    match item.kind {
        LibraryKind::Video => duration,
        LibraryKind::Audio => {
            format!("{duration}  ·  {}", i18n::t(Key::TimelineAudio))
        }
        LibraryKind::Image => i18n::t(Key::LibraryPhoto).to_string(),
    }
}

fn asset_click(
    cx: &mut Context<Workspace>,
    id: u64,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(
        move |this: &mut Workspace, event: &gpui::ClickEvent, window, cx| {
            if event.click_count() >= 2 {
                this.handle_action(UiAction::AddAsset(id), window, cx);
            } else {
                this.handle_action(UiAction::SelectAsset(id), window, cx);
            }
        },
    )
}

fn asset_right_click(
    cx: &mut Context<Workspace>,
    item: &LibraryItemView,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let id = item.id;
    let menu = asset_menu_items(item);
    cx.listener(
        move |this: &mut Workspace, event: &MouseDownEvent, window, cx| {
            // A right-click picks the item first, as in the original.
            this.handle_action(UiAction::SelectAsset(id), window, cx);
            this.open_context_menu_core(
                "asset",
                f32::from(event.position.x),
                f32::from(event.position.y),
                menu.clone(),
            );
            // Keep the grid's own right-click (panel menu) from replacing it.
            cx.stop_propagation();
            cx.notify();
        },
    )
}

/// A library item as a thumbnail tile (`AssetTile`, LibraryView.swift:541–592).
fn asset_tile(item: &LibraryItemView, cx: &mut Context<Workspace>) -> gpui::Stateful<gpui::Div> {
    let id = item.id;
    let dimensions = if item.offline {
        Some(i18n::t(Key::LibraryOffline).to_string())
    } else if !item.audio_only && item.width > 0 && item.height > 0 {
        Some(format!("{}×{}", item.width, item.height))
    } else {
        None
    };
    div()
        .id(SharedString::from(format!("tile-{id}")))
        .rounded(px(9.0))
        .when(item.selected, |tile| {
            tile.border_1().border_color(rgb(theme::p().accent))
        })
        .on_click(asset_click(cx, id))
        .on_mouse_down(MouseButton::Right, asset_right_click(cx, item))
        .child(widgets::grid_tile(
            item.thumb.clone(),
            &item.name,
            item.duration,
            dimensions.as_deref(),
        ))
}

/// A library item as a list row (`AssetRow`, LibraryView.swift:459–530):
/// small thumbnail, name, duration / kind, size or Offline.
fn asset_row(item: &LibraryItemView, cx: &mut Context<Workspace>) -> gpui::Stateful<gpui::Div> {
    let id = item.id;
    let detail = if item.offline {
        i18n::t(Key::LibraryOffline).to_string()
    } else if !item.audio_only && item.width > 0 && item.height > 0 {
        format!("{}×{}", item.width, item.height)
    } else {
        String::new()
    };
    let mut thumb = div()
        .w(px(48.0))
        .h(px(27.0))
        .rounded(px(5.0))
        .bg(rgb(theme::p().field))
        .overflow_hidden()
        .flex_none();
    if let Some(image) = item.thumb.clone() {
        thumb = thumb.child(
            gpui::img(image)
                .w_full()
                .h_full()
                .object_fit(gpui::ObjectFit::Cover),
        );
    } else {
        thumb = thumb.child(
            div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text_faint))
                .child(match item.kind {
                    LibraryKind::Audio => "♪",
                    LibraryKind::Image => "▣",
                    LibraryKind::Video => "▶",
                }),
        );
    }
    div()
        .id(SharedString::from(format!("row-{id}")))
        .h(px(40.0))
        .flex()
        .items_center()
        .gap(px(9.0))
        .px(px(4.0))
        .rounded(px(7.0))
        .flex_none()
        .when(item.selected, |row| {
            row.bg(rgb(theme::p().field))
                .border_1()
                .border_color(rgb(theme::p().accent))
        })
        .on_click(asset_click(cx, id))
        .on_mouse_down(MouseButton::Right, asset_right_click(cx, item))
        .child(thumb)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(if item.selected {
                            theme::p().text
                        } else {
                            theme::p().text_dim
                        }))
                        .truncate()
                        .child(SharedString::from(item.name.clone())),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_family(theme::MONO)
                        .text_color(rgb(theme::p().text_faint))
                        .truncate()
                        .child(SharedString::from(if detail.is_empty() {
                            asset_detail(item)
                        } else {
                            format!("{}  ·  {}", asset_detail(item), detail)
                        })),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64) -> LibraryItemView {
        LibraryItemView {
            id,
            name: "clip".into(),
            duration: 4.0,
            width: 320,
            height: 180,
            audio_only: false,
            kind: LibraryKind::Video,
            path: "/media/clip.mp4".into(),
            matches_sequence: false,
            used_clips: 0,
            offline: false,
            selected: false,
            thumb: None,
            scrub: None,
        }
    }

    fn entry<'a>(items: &'a [MenuItem], id: &str) -> &'a MenuEntry {
        items
            .iter()
            .find_map(|item| match item {
                MenuItem::Entry(entry) if entry.id == id => Some(entry),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no menu entry {id}"))
    }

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

    #[test]
    fn asset_menu_matches_the_originals_items_and_enablement() {
        // An online video with a different sequence size: Match is enabled.
        let video = item(7);
        let menu = asset_menu_items(&video);
        let ids: Vec<&str> = menu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry.id.as_str()),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(ids, ["add", "match", "reveal", "reload", "delete"]);
        assert!(entry(&menu, "add").enabled);
        assert_eq!(entry(&menu, "add").action, Some(UiAction::AddAsset(7)));
        assert!(entry(&menu, "match").enabled);
        assert_eq!(
            entry(&menu, "match").action,
            Some(UiAction::MatchSequence(7))
        );
        assert_eq!(
            entry(&menu, "reveal").action,
            Some(UiAction::RevealAsset(7))
        );
        assert_eq!(
            entry(&menu, "reload").action,
            Some(UiAction::ReloadAsset(7))
        );
        assert_eq!(
            entry(&menu, "delete").action,
            Some(UiAction::DeleteAsset(7))
        );
        assert_eq!(menu.len(), 6, "one separator before Delete");

        // Matching sequence: Match Sequence to Clip is disabled, not hidden.
        let mut matching = item(8);
        matching.matches_sequence = true;
        let menu = asset_menu_items(&matching);
        assert!(!entry(&menu, "match").enabled);

        // Audio has no Match; image has no Match either.
        let mut audio = item(9);
        audio.kind = LibraryKind::Audio;
        audio.audio_only = true;
        let menu = asset_menu_items(&audio);
        assert!(menu.iter().all(|item| match item {
            MenuItem::Entry(entry) => entry.id != "match",
            MenuItem::Separator => true,
        }));
        let mut image = item(10);
        image.kind = LibraryKind::Image;
        let menu = asset_menu_items(&image);
        assert!(menu.iter().all(|item| match item {
            MenuItem::Entry(entry) => entry.id != "match",
            MenuItem::Separator => true,
        }));

        // Offline: Locate… first, no Reload from Disk.
        let mut offline = item(11);
        offline.offline = true;
        let menu = asset_menu_items(&offline);
        let ids: Vec<&str> = menu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry.id.as_str()),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(ids, ["locate", "add", "match", "reveal", "delete"]);
        assert_eq!(
            entry(&menu, "locate").action,
            Some(UiAction::RelinkStart(11))
        );
        assert_eq!(menu[1], MenuItem::Separator);
    }

    #[test]
    fn folder_and_panel_menus_match_the_original_entries() {
        let menu = folder_menu_items("/media/B-roll", false, true);
        let ids: Vec<&str> = menu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry.id.as_str()),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(ids, ["open", "reload-folder", "reveal", "delete"]);
        assert_eq!(
            entry(&menu, "open").action,
            Some(UiAction::OpenFolder("/media/B-roll".into()))
        );
        assert_eq!(
            entry(&menu, "reload-folder").action,
            Some(UiAction::ReloadFolder("/media/B-roll".into()))
        );
        assert_eq!(
            entry(&menu, "reveal").action,
            Some(UiAction::RevealFolder("/media/B-roll".into()))
        );
        assert_eq!(
            entry(&menu, "delete").action,
            Some(UiAction::DeleteFolder("/media/B-roll".into()))
        );
        // A missing linked folder offers Locate… first and has nothing to
        // reload or reveal.
        let missing = folder_menu_items("/media/Gone", true, true);
        let ids: Vec<&str> = missing
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry.id.as_str()),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(ids, ["locate", "open", "delete"]);
        assert_eq!(
            entry(&missing, "locate").action,
            Some(UiAction::LocateFolderStart("/media/Gone".into()))
        );
        assert_eq!(missing[1], MenuItem::Separator);
        // A subfolder of a missing folder (not a linked root) has no Locate.
        let nested = folder_menu_items("/media/Gone/Sub", true, false);
        assert!(nested.iter().all(|item| match item {
            MenuItem::Entry(entry) => entry.id != "locate" && entry.id != "reload-folder",
            MenuItem::Separator => true,
        }));

        let panel = panel_menu_items(MediaLibraryLayout::List);
        assert_eq!(
            entry(&panel, "add-text").action,
            Some(UiAction::Command("addText"))
        );
        assert_eq!(
            entry(&panel, "add-solid").action,
            Some(UiAction::Command("addSolid"))
        );
        assert_eq!(
            entry(&panel, "import").action,
            Some(UiAction::Command("importMedia"))
        );
        let view_as = entry(&panel, "view-as");
        assert!(!view_as.submenu.is_empty());
        let sub: Vec<&MenuEntry> = view_as
            .submenu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(sub.len(), 2);
        assert!(!sub[0].checked, "thumbnails is not the current layout");
        assert!(sub[1].checked, "list is checked");
        assert_eq!(sub[0].action, Some(UiAction::SetMediaLayout(0)));
        assert_eq!(sub[1].action, Some(UiAction::SetMediaLayout(1)));
        // In the thumbnails layout the check moves.
        let panel = panel_menu_items(MediaLibraryLayout::Thumbnails);
        let view_as = entry(&panel, "view-as");
        let checks: Vec<bool> = view_as
            .submenu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry.checked),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(checks, [true, false]);
    }

    #[test]
    fn the_tree_splits_items_between_folders_and_the_top() {
        let folders = vec![FolderView {
            path: "/media/B-roll".into(),
            name: "B-roll".into(),
            missing: false,
        }];
        let mut top = item(1);
        top.path = "/other/top.mp4".into();
        let mut in_root = item(2);
        in_root.path = "/media/B-roll/root.mp4".into();
        let mut in_sub = item(3);
        in_sub.path = "/media/B-roll/Drone/sky.mp4".into();
        let items = vec![top, in_root, in_sub];
        let tree = media_tree(&folders, &items);
        assert_eq!(tree.folders_in(None), ["/media/B-roll"]);
        assert_eq!(
            tree.folders_in(Some("/media/B-roll")),
            ["/media/B-roll/Drone"]
        );
        assert!(item_in_folder(&tree, &items[0], None));
        assert!(!item_in_folder(&tree, &items[1], None));
        assert!(item_in_folder(&tree, &items[1], Some("/media/B-roll")));
        assert!(!item_in_folder(&tree, &items[2], Some("/media/B-roll")));
        assert!(item_in_folder(
            &tree,
            &items[2],
            Some("/media/B-roll/Drone")
        ));
        assert_eq!(tree.count_under("/media/B-roll"), 2);
        assert_eq!(tree.count_under("/media/B-roll/Drone"), 1);

        // Searching inside a folder keeps only that folder's subtree (the
        // original `tree.assets(under:)`); at the top the query sees the
        // whole library; without a query only the direct items are shown.
        let in_search = shown_items(&tree, &items, Some("/media/B-roll"), true);
        assert_eq!(in_search.len(), 2, "in_root and in_sub, not the top item");
        assert!(
            in_search
                .iter()
                .all(|item| item.path.contains("/media/B-roll/"))
        );
        let top_search = shown_items(&tree, &items, None, true);
        assert_eq!(top_search.len(), 3, "the top searches the whole library");
        let direct = shown_items(&tree, &items, Some("/media/B-roll"), false);
        assert_eq!(direct.len(), 1, "the folder's direct items only");
        let sub = shown_items(&tree, &items, Some("/media/B-roll/Drone"), false);
        assert_eq!(sub.len(), 1);
        // Another folder's subtree never matches the open folder's search.
        let other = shown_items(&tree, &items, Some("/media/Other"), true);
        assert!(other.is_empty());
        // Focusing the search box without typing is not a search: the open
        // folder keeps showing its direct items and subfolders.
        assert!(!search_active(""));
        assert!(!search_active("   "));
        assert!(search_active("clip"));
        assert_eq!(
            shown_items(&tree, &items, Some("/media/B-roll"), search_active("")).len(),
            direct.len(),
            "focus without a query matches the non-search folder view"
        );
        assert_eq!(
            tree.folders_in(Some("/media/B-roll")),
            ["/media/B-roll/Drone"],
            "subfolders stay while the query is empty"
        );
    }

    #[test]
    fn folder_missing_uses_the_dir_cache_and_only_probes_on_a_miss() {
        let probes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = probes.clone();
        let cache = crate::folder_cache::DirCache::with_probe(move |path| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            path == "/media/B-roll"
        });
        let folders = vec![FolderView {
            path: "/media/Linked".into(),
            name: "Linked".into(),
            missing: true,
        }];
        let mut in_root = item(1);
        in_root.path = "/media/Linked/a.mp4".into();
        let mut in_sub = item(2);
        in_sub.path = "/media/B-roll/Sub/b.mp4".into();
        let items = vec![in_root, in_sub];
        let tree = media_tree(&folders, &items);

        // A linked root's missing flag comes from the backend's snapshot: no
        // probe at all.
        assert!(folder_missing(&tree, "/media/Linked", &folders, &cache));
        assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 0);

        // A subfolder is probed once and remembered across frames.
        assert!(!folder_missing(&tree, "/media/B-roll", &folders, &cache));
        assert!(!folder_missing(&tree, "/media/B-roll", &folders, &cache));
        assert!(folder_missing(&tree, "/media/Gone", &folders, &cache));
        assert!(folder_missing(&tree, "/media/Gone", &folders, &cache));
        assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 2);

        // A refresh/folder switch invalidates: the next frame probes again.
        cache.invalidate();
        assert!(!folder_missing(&tree, "/media/B-roll", &folders, &cache));
        assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 3);
    }
}

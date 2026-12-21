//! The shared self-drawn context menu: library items, folders, the library
//! panel's own right-click menu and the track headers all open the same popup
//! here (the original uses SwiftUI `.contextMenu`). A menu is a list of
//! entries anchored at the pointer, with optional one-level submenus (the
//! track header's Duck Under), check marks and disabled entries.
//!
//! The pure builders live with the views that own them (`library.rs`,
//! `timeline/track_header.rs`) and return [`MenuItem`] lists so tests can
//! check enablement and actions without a window. The overlay renders them,
//! records its bounds in [`OpenMenu::bounds`] so the root mouse-down and Esc
//! can close it when the click is outside, and dispatches the entry's
//! [`UiAction`].

use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, Context, InteractiveElement, MouseButton, MouseDownEvent, Pixels, SharedString, div,
    prelude::*, px,
};

use crate::content::{UiAction, Workspace, action_listener};
use crate::theme;

/// Menu card width (the label column plus lead/trail space).
pub const MENU_WIDTH: f32 = 220.0;
/// One entry's height.
pub const ENTRY_HEIGHT: f32 = 26.0;
/// One separator row's height (a hairline centred in it).
pub const SEPARATOR_HEIGHT: f32 = 9.0;
/// Card padding above the first and below the last entry.
pub const CARD_PADDING: f32 = 6.0;

/// One row of a context menu.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuItem {
    Separator,
    Entry(MenuEntry),
}

/// One actionable row.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuEntry {
    /// Stable id suffix for the row's element id (tests and rendering).
    pub id: String,
    pub label: String,
    pub enabled: bool,
    pub checked: bool,
    /// What clicking the row runs (`None`: a parent row with only a
    /// submenu, or a disabled row).
    pub action: Option<UiAction>,
    /// A one-level submenu opened beside the row (empty when none).
    pub submenu: Vec<MenuItem>,
}

impl MenuEntry {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        MenuEntry {
            id: id.into(),
            label: label.into(),
            enabled: true,
            checked: false,
            action: None,
            submenu: Vec::new(),
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn action(mut self, action: UiAction) -> Self {
        self.action = Some(action);
        self
    }

    pub fn submenu(mut self, submenu: Vec<MenuItem>) -> Self {
        self.submenu = submenu;
        self
    }
}

/// A menu that is open: where it was opened and its rows.
#[derive(Clone)]
pub struct OpenMenu {
    /// Pointer position (window coordinates) the menu opens at.
    pub anchor: (f32, f32),
    /// Which view opened it ("asset", "folder", "panel", "track"): the
    /// rendered element ids carry it so two menus never collide.
    pub kind: &'static str,
    pub items: Vec<MenuItem>,
    /// The entry whose submenu is open, if any.
    pub open_submenu: Option<usize>,
    /// Laid-out bounds (window coordinates) of the card and any open
    /// submenu, recorded by the last paint so a click outside closes it.
    pub bounds: Arc<Mutex<Vec<Bounds<Pixels>>>>,
}

impl OpenMenu {
    pub fn new(kind: &'static str, anchor: (f32, f32), items: Vec<MenuItem>) -> Self {
        OpenMenu {
            anchor,
            kind,
            items,
            open_submenu: None,
            bounds: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Drops the bounds recorded by the previous frame. Called at the start
    /// of every overlay render so only this frame's cards are checked by the
    /// click-outside handlers (no growth, no stale submenu position).
    pub fn clear_bounds(&self) {
        if let Ok(mut bounds) = self.bounds.lock() {
            bounds.clear();
        }
    }
}

/// The pixel height of one menu item row.
pub fn row_height(item: &MenuItem) -> f32 {
    match item {
        MenuItem::Separator => SEPARATOR_HEIGHT,
        MenuItem::Entry(_) => ENTRY_HEIGHT,
    }
}

/// The total height of a list of menu rows (without the card padding).
pub fn items_height(items: &[MenuItem]) -> f32 {
    items.iter().map(row_height).sum()
}

/// Where the menu card sits for a pointer at `anchor` inside a window of
/// `viewport`: right/below the pointer unless that would overflow, then
/// flipped to the other side, always at least `margin` inside the window.
pub fn clamp_anchor(
    anchor: (f32, f32),
    viewport: (f32, f32),
    height: f32,
    margin: f32,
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
    let mut x = anchor.0;
    if x + MENU_WIDTH + margin > vw {
        x = (anchor.0 - MENU_WIDTH).max(margin);
    }
    x = x.clamp(margin, (vw - MENU_WIDTH - margin).max(margin));
    let mut y = anchor.1;
    if y + height + margin > vh {
        y = (anchor.1 - height).max(margin);
    }
    y = y.clamp(margin, (vh - height - margin).max(margin));
    (x, y)
}

/// Whether a window point falls inside any of the given bounds.
pub fn point_in_any(bounds: &[Bounds<Pixels>], x: Pixels, y: Pixels) -> bool {
    bounds.iter().any(|bounds| {
        x >= bounds.origin.x
            && x < bounds.origin.x + bounds.size.width
            && y >= bounds.origin.y
            && y < bounds.origin.y + bounds.size.height
    })
}

fn row(
    menu_kind: &'static str,
    index: usize,
    entry: &MenuEntry,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let has_submenu = !entry.submenu.is_empty();
    let mut row = div()
        .id(SharedString::from(format!(
            "{menu_kind}-menu-{index}-{}",
            entry.id
        )))
        .h(px(ENTRY_HEIGHT))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(12.0))
        .text_color(if entry.enabled {
            theme::c(theme::p().text)
        } else {
            theme::c(theme::p().text_faint)
        })
        .when(entry.enabled, |row| {
            if let Some(action) = &entry.action {
                row.on_click(action_listener(cx, action.clone()))
            } else if has_submenu {
                row.on_click(action_listener(cx, UiAction::ToggleSubmenu(index)))
            } else {
                row
            }
        })
        .when(!entry.enabled, |row| row.opacity(0.45))
        .child(
            div()
                .w(px(12.0))
                .flex_none()
                .child(if entry.checked { "✓" } else { "" }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(SharedString::from(entry.label.clone())),
        );
    if has_submenu {
        row = row.child(div().flex_none().child("▸"));
    }
    row
}

fn card_body(
    menu_kind: &'static str,
    items: &[MenuItem],
    offset: usize,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let mut card = div().flex().flex_col().py(px(CARD_PADDING));
    for (i, item) in items.iter().enumerate() {
        match item {
            MenuItem::Separator => {
                card = card.child(
                    div().h(px(SEPARATOR_HEIGHT)).flex().items_center().child(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .bg(theme::ink(theme::p().stroke_alpha)),
                    ),
                );
            }
            MenuItem::Entry(entry) => {
                card = card.child(row(menu_kind, offset + i, entry, cx));
            }
        }
    }
    card
}

/// Stops a left/right mouse-down on a popup card from reaching the controls
/// painted underneath it. GPUI's hit test collects every overlapping hitbox
/// unless `.occlude()` cuts it, and popup cards deliberately avoid `.occlude()`
/// (it breaks root-level move/up drags, Wave 6/7). Instead the card root
/// listens in the bubble phase: its rows' mouse-down listeners run first
/// (recording their pending click), then this guard stops propagation before
/// the lanes / inspector / root handlers see the press.
pub(crate) fn block_popup_mouse_down<E: InteractiveElement>(
    element: E,
    cx: &mut Context<Workspace>,
) -> E {
    element
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_: &mut Workspace, _: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|_: &mut Workspace, _: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
            }),
        )
}

/// The open context menu as an overlay: the card at the clamped pointer and,
/// when an entry with a submenu is expanded, its submenu card beside the
/// row. Both cards record their bounds so a click outside closes the menu.
pub fn overlay(menu: &OpenMenu, viewport: (f32, f32), cx: &mut Context<Workspace>) -> gpui::Div {
    // Only this frame's cards count for click-outside: clear what the
    // previous frame recorded before the new cards paint their bounds.
    menu.clear_bounds();
    let height = items_height(&menu.items) + CARD_PADDING * 2.0;
    let (x, y) = clamp_anchor(menu.anchor, viewport, height, 6.0);
    // The cards are positioned in window coordinates; the wrapper fills the
    // window so the absolute cards lay out inside the root's relative box
    // (a zero-sized static flex item let the cards vanish in GPUI's paint).
    let mut cards = div().absolute().top_0().left_0().size_full();
    cards = cards.child(block_popup_mouse_down(
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(MENU_WIDTH))
            .rounded(px(8.0))
            .bg(theme::c(theme::p().panel))
            .border_1()
            .border_color(theme::ink(theme::p().stroke_alpha))
            .flex()
            .flex_col()
            .child(bounds_canvas(menu.bounds.clone()))
            .child(card_body(menu.kind, &menu.items, 0, cx)),
        cx,
    ));
    if let Some(index) = menu.open_submenu
        && let Some(MenuItem::Entry(entry)) = menu.items.get(index)
        && !entry.submenu.is_empty()
    {
        let before: f32 = menu.items[..index].iter().map(row_height).sum();
        let sub_height = items_height(&entry.submenu) + CARD_PADDING * 2.0;
        let mut sx = x + MENU_WIDTH + 2.0;
        if sx + MENU_WIDTH > viewport.0.max(MENU_WIDTH) - 6.0 {
            sx = (x - MENU_WIDTH - 2.0).max(6.0);
        }
        let mut sy = y + CARD_PADDING + before;
        if sy + sub_height + 6.0 > viewport.1.max(sub_height) {
            sy = (viewport.1 - sub_height - 6.0).max(6.0);
        }
        cards = cards.child(block_popup_mouse_down(
            div()
                .absolute()
                .left(px(sx))
                .top(px(sy))
                .w(px(MENU_WIDTH))
                .rounded(px(8.0))
                .bg(theme::c(theme::p().panel))
                .border_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
                .flex()
                .flex_col()
                .child(bounds_canvas(menu.bounds.clone()))
                .child(card_body(menu.kind, &entry.submenu, 1000, cx)),
            cx,
        ));
    }
    cards
}

/// Records one menu card's laid-out bounds (window coordinates) so a click
/// outside every card closes the menu.
fn bounds_canvas(slot: Arc<Mutex<Vec<Bounds<Pixels>>>>) -> impl IntoElement {
    crate::widgets::canvas_of(move |bounds, _window, _cx| {
        if let Ok(mut guard) = slot.lock() {
            guard.push(bounds);
        }
    })
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn menu_anchor_flips_inside_the_window() {
        // Room on both sides: opens right at the pointer.
        assert_eq!(
            clamp_anchor((100.0, 100.0), (1000.0, 800.0), 100.0, 6.0),
            (100.0, 100.0)
        );
        // Near the right edge: flips to the left of the pointer.
        let (x, _) = clamp_anchor((950.0, 100.0), (1000.0, 800.0), 100.0, 6.0);
        assert_eq!(x, 950.0 - MENU_WIDTH);
        // Near the bottom: flips above the pointer.
        let (_, y) = clamp_anchor((100.0, 780.0), (1000.0, 800.0), 100.0, 6.0);
        assert_eq!(y, 680.0);
        // A window smaller than the menu keeps it at the margin.
        let (x, y) = clamp_anchor((10.0, 10.0), (100.0, 50.0), 100.0, 6.0);
        assert_eq!((x, y), (6.0, 6.0));
    }

    #[test]
    fn entry_builders_chain() {
        let entry = MenuEntry::new("delete", "Delete")
            .enabled(false)
            .checked(true)
            .action(UiAction::DeleteAsset(7));
        assert!(!entry.enabled);
        assert!(entry.checked);
        assert_eq!(entry.action, Some(UiAction::DeleteAsset(7)));
        let parent = MenuEntry::new("duck", "Duck Under").submenu(vec![MenuItem::Separator]);
        assert_eq!(parent.submenu.len(), 1);
        assert_eq!(
            items_height(&[MenuItem::Separator, MenuItem::Entry(parent)]),
            35.0
        );
    }

    #[test]
    fn clearing_bounds_drops_the_previous_frames_cards() {
        let menu = OpenMenu::new("caption", (10.0, 10.0), Vec::new());
        let card = Bounds {
            origin: point(px(10.0), px(10.0)),
            size: size(px(MENU_WIDTH), px(80.0)),
        };
        menu.bounds.lock().unwrap().push(card);
        menu.bounds.lock().unwrap().push(card);
        assert_eq!(menu.bounds.lock().unwrap().len(), 2);
        menu.clear_bounds();
        assert!(menu.bounds.lock().unwrap().is_empty());
        assert!(!point_in_any(
            &menu.bounds.lock().unwrap(),
            px(20.0),
            px(20.0)
        ));
    }

    #[test]
    fn a_point_inside_any_card_counts_as_inside() {
        let card = Bounds {
            origin: point(px(10.0), px(20.0)),
            size: size(px(100.0), px(50.0)),
        };
        assert!(point_in_any(&[card], px(10.0), px(20.0)));
        assert!(point_in_any(&[card], px(109.0), px(69.0)));
        assert!(!point_in_any(&[card], px(110.0), px(40.0)));
        assert!(!point_in_any(&[card], px(20.0), px(70.0)));
        assert!(!point_in_any(&[], px(20.0), px(30.0)));
    }
}

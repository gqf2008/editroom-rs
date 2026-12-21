//! The track headers' 176pt column: the corner above (level with the ruler),
//! the + Video / + Audio zones, and one header per track with its keys —
//! eye and lock for video, M / S / lock, gain pill and meter for audio
//! (TrackHeaders / TrackHeader, TimelinePanel.swift:470–753).
//!
//! A track's name shows after its label ("A1 · Voice"); double-clicking the
//! label edits it in place (Enter or losing focus keeps it, empty clears it,
//! Esc cancels), and right-clicking opens the header's menu: Name/Rename
//! Track…, Clear Name, Duck Under ▸ (None / other audio tracks / Down
//! 6–24 dB), Add Video/Audio Track and Delete Track (only while more than
//! one track of the kind exists).

use gpui::{
    ClickEvent, Context, CursorStyle, MouseButton, MouseDownEvent, SharedString, div, prelude::*,
    px,
};

use crate::content::{UiAction, Workspace, action_listener, add_track_command};
use crate::context_menu::{MenuEntry, MenuItem};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::state::{TextFocus, UiState};
use crate::theme;
use crate::timeline::geometry::HeaderCellKind;
use crate::view_model::{CaptionsView, TrackKind, TrackView};
use crate::widgets::{self, MiniKeyContent};

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// A "+ Video" / "+ Audio" drop zone: 26pt, faint label, hairline under.
/// A click runs its Add Track command (`TimelinePanel.swift:470–525`,
/// `AddTrackButton` → `model.addTrack(.video/.audio)`). `height` is the
/// lane band's height from `geometry::header_cells` (26 pt, no gap after
/// the zone), and the cell never shrinks: the column clips overflow.
fn add_zone(
    label: &'static str,
    command: &'static str,
    id: &'static str,
    height: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(height))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.0))
        .pl(px(14.0))
        .border_b_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .text_size(px(10.5))
        .text_color(rgb(theme::p().text_faint))
        .child("+")
        .child(label)
        .on_click(action_listener(cx, UiAction::Command(command)))
}

/// The gain pill's text: one decimal, a real minus sign for negative levels.
fn format_gain_pill(db: f32) -> String {
    if db < 0.0 {
        format!("−{:.1}", -db)
    } else {
        format!("{:.1}", db)
    }
}

/// The right-click menu for one track header (`TimelinePanel.swift:706–741`):
/// Name/Rename Track…, Clear Name (when named), Duck Under ▸ for audio
/// tracks (None / each other audio track "A1  name" / Down 6–24 dB, the
/// current choice checked), Add Video Track, Add Audio Track, and Delete
/// Track — only while more than one track of that kind exists.
pub fn track_menu_items(track: &TrackView, tracks: &[TrackView]) -> Vec<MenuItem> {
    let named = track.name.as_deref().is_some_and(|name| !name.is_empty());
    let mut items = vec![MenuItem::Entry(
        MenuEntry::new(
            "rename",
            i18n::t(if named {
                Key::MenuRenameTrack
            } else {
                Key::MenuNameTrack
            }),
        )
        .action(UiAction::StartRenameTrack(track.id)),
    )];
    if named {
        items.push(MenuItem::Entry(
            MenuEntry::new("clear-name", i18n::t(Key::MenuClearName))
                .action(UiAction::ClearTrackName(track.id)),
        ));
    }
    items.push(MenuItem::Separator);
    if track.kind == TrackKind::Audio {
        let mut submenu = vec![MenuItem::Entry(
            MenuEntry::new("duck-none", i18n::t(Key::MenuDuckNone))
                .checked(track.duck_under.is_none())
                .action(UiAction::DuckTrack {
                    track: track.id,
                    under: None,
                }),
        )];
        submenu.push(MenuItem::Separator);
        for other in tracks
            .iter()
            .filter(|other| other.kind == TrackKind::Audio && other.id != track.id)
        {
            let label = match other.name.as_deref().filter(|name| !name.is_empty()) {
                Some(name) => format!("{}  {name}", other.label),
                None => other.label.clone(),
            };
            submenu.push(MenuItem::Entry(
                MenuEntry::new(format!("duck-under-{}", other.id), label)
                    .checked(track.duck_under == Some(other.id))
                    .action(UiAction::DuckTrack {
                        track: track.id,
                        under: Some(other.id),
                    }),
            ));
        }
        submenu.push(MenuItem::Separator);
        for db in [-6.0_f64, -12.0, -18.0, -24.0] {
            submenu.push(MenuItem::Entry(
                MenuEntry::new(
                    format!("duck-db-{}", (-db) as i64),
                    crate::tf!(i18n::t(Key::MenuDuckDownDb), (-db) as i64),
                )
                .checked((f64::from(track.duck_db) - db).abs() < 0.01)
                .action(UiAction::DuckAmount {
                    track: track.id,
                    db,
                }),
            ));
        }
        items.push(MenuItem::Entry(
            MenuEntry::new("duck", i18n::t(Key::MenuDuckUnder)).submenu(submenu),
        ));
        items.push(MenuItem::Separator);
    }
    items.push(MenuItem::Entry(
        MenuEntry::new("add-video", i18n::t(Key::CommandAddVideoTrack))
            .action(UiAction::Command(add_track_command(false))),
    ));
    items.push(MenuItem::Entry(
        MenuEntry::new("add-audio", i18n::t(Key::CommandAddAudioTrack))
            .action(UiAction::Command(add_track_command(true))),
    ));
    let same_kind = tracks
        .iter()
        .filter(|other| other.kind == track.kind)
        .count();
    if same_kind > 1 {
        items.push(MenuItem::Separator);
        items.push(MenuItem::Entry(
            MenuEntry::new("delete", i18n::t(Key::MenuDeleteTrack))
                .action(UiAction::DeleteTrack(track.id)),
        ));
    }
    items
}

/// The caption track's header menu (`CaptionHeader.contextMenu`,
/// `TimelinePanel.swift:546–550`): Show/Hide Captions, then Delete Caption
/// Track. Built as a pure list so the entries can be tested without a
/// window.
pub fn caption_menu_items(hidden: bool) -> Vec<MenuItem> {
    vec![
        caption_hidden_entry(hidden),
        MenuItem::Separator,
        caption_delete_track_entry(),
    ]
}

fn caption_hidden_entry(hidden: bool) -> MenuItem {
    MenuItem::Entry(
        MenuEntry::new(
            "caption-hidden",
            i18n::t(if hidden {
                Key::MenuShowCaptions
            } else {
                Key::MenuHideCaptions
            }),
        )
        .action(UiAction::CaptionHidden(!hidden)),
    )
}

fn caption_delete_track_entry() -> MenuItem {
    MenuItem::Entry(
        MenuEntry::new("caption-delete-track", i18n::t(Key::MenuDeleteCaptionTrack))
            .action(UiAction::CaptionRemoveTrack),
    )
}

/// The caption row's right-click menu (`TimelineCanvas.menu(for:)`,
/// `TimelineCanvas.swift:1156–1170`): on a block — Edit Caption, Delete
/// Caption(s) (plural while several blocks are picked), Remove Captions from
/// Clip (when the block's clip is known), a separator, then Show/Hide
/// Captions and Delete Caption Track; on empty track — just the track items.
/// The caller has already picked the block when it was not selected
/// (original: `if !model.captionSelection.contains(b.id) {
/// model.selectCaptions([b.id]) }`), so `selection_count` is the label's
/// plural rule.
pub fn caption_block_menu_items(
    block_id: &str,
    clip_id: Option<u64>,
    hidden: bool,
    selection_count: usize,
) -> Vec<MenuItem> {
    let mut items = vec![
        MenuItem::Entry(
            MenuEntry::new("caption-edit", i18n::t(Key::MenuEditCaption))
                .action(UiAction::CaptionEditBlock(block_id.to_string())),
        ),
        MenuItem::Entry(
            MenuEntry::new(
                "caption-delete",
                i18n::t(if selection_count > 1 {
                    Key::MenuDeleteCaptions
                } else {
                    Key::MenuDeleteCaption
                }),
            )
            .action(UiAction::CaptionDeleteSelected),
        ),
    ];
    if let Some(clip_id) = clip_id {
        items.push(MenuItem::Entry(
            MenuEntry::new(
                "caption-remove-clip",
                i18n::t(Key::MenuRemoveCaptionsFromClip),
            )
            .action(UiAction::CaptionRemoveFromClip(clip_id)),
        ));
    }
    items.push(MenuItem::Separator);
    // Original TimelineCanvas.swift:1156–1170: the block items, one
    // separator, then Show/Hide Captions and Delete Caption Track (no second
    // separator — the track header's own menu has that one).
    items.push(caption_hidden_entry(hidden));
    items.push(caption_delete_track_entry());
    items
}

/// The caption track's header: C1, its eye, and a click shows the caption
/// style in the inspector (`CaptionHeader`, `TimelinePanel.swift:513–551`).
/// The eye toggles `hidden` (one Editor undo step); right-click opens
/// Show/Hide Captions and Delete Caption Track.
fn caption_header(
    captions: &CaptionsView,
    state: &UiState,
    height: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let hidden = captions.hidden;
    let focused = state.captions_focused || !state.caption_selection.is_empty();
    let menu_items = caption_menu_items(hidden);
    div()
        .id("caption-header")
        .h(px(height))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.0))
        .pl(px(12.0))
        .pr(px(6.0))
        .bg(rgb(theme::p().panel))
        .border_b_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .on_click(action_listener(cx, UiAction::CaptionFocusHeader))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(
                move |this: &mut Workspace, event: &MouseDownEvent, _w, cx| {
                    this.open_context_menu_core(
                        "caption",
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        menu_items.clone(),
                    );
                    cx.notify();
                },
            ),
        )
        .child(
            div()
                .w(px(24.0))
                .flex_none()
                .text_size(px(11.5))
                .font_family(theme::MONO)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(if hidden {
                    theme::p().text_faint
                } else {
                    theme::p().text
                }))
                .child("C1"),
        )
        .child(
            crate::tooltip::with_tooltip(
                widgets::mini_key(MiniKeyContent::Icon(Icon::Eye, hidden))
                    .id("caption-eye")
                    .when(!hidden, |key| key.hover(widgets::hover_bg)),
                i18n::t(if hidden {
                    Key::MenuShowCaptions
                } else {
                    Key::MenuHideCaptions
                }),
            )
            .on_click(cx.listener(
                move |this: &mut Workspace, _: &ClickEvent, _w, cx| {
                    // The header's click focuses the inspector; the eye only
                    // toggles the track.
                    cx.stop_propagation();
                    this.caption_hidden_core(!hidden);
                    cx.notify();
                },
            )),
        )
        .child(
            div()
                .pl(px(4.0))
                .text_size(px(10.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(if focused {
                    theme::p().text
                } else {
                    theme::p().text_dim
                }))
                .child(i18n::t(Key::TimelineCaptionLabel)),
        )
}

/// One track's header cell: 56pt + hairline (mock `.head` h56). The M / S /
/// eye / lock keys toggle their switch (`TimelinePanel.swift:606–742`); the
/// gain pill drags sideways to change the track's level (`GainPill`).
fn track_header(
    track: &TrackView,
    tracks: &[TrackView],
    state: &UiState,
    height: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let off = track.locked || track.hidden;
    let is_audio = track.kind == TrackKind::Audio;
    let track_id = track.id;
    let renaming = state.renaming_track == Some(track_id);
    let track_menu_row = track_menu_items(track, tracks);
    let mut label_area = div()
        .id(SharedString::from(format!("track-label-{track_id}")))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(3.0))
        .child(
            div()
                .flex_none()
                .text_size(px(11.5))
                .font_family(theme::MONO)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if off {
                    rgb(theme::p().text_faint)
                } else {
                    rgb(theme::p().text)
                })
                .child(SharedString::from(track.label.clone())),
        )
        .on_click(cx.listener(
            move |this: &mut Workspace, event: &ClickEvent, _window, cx| {
                if event.click_count() >= 2 {
                    // Double-clicking the inline editor itself keeps the
                    // draft; another track starts its own edit.
                    this.track_label_double_click_core(track_id);
                    cx.notify();
                }
            },
        ));
    if track.ducks_under {
        label_area = label_area.child(crate::icons::icon(
            Icon::ArrowDown,
            9.0,
            rgb(theme::p().accent),
        ));
    }
    if renaming {
        let shown = if state.track_name.is_empty() {
            i18n::t(Key::TrackNamePlaceholder).to_string()
        } else {
            format!("{}|", state.track_name)
        };
        label_area = label_area.child(
            div()
                .id(SharedString::from(format!("track-name-edit-{track_id}")))
                .flex_1()
                .min_w_0()
                .h(px(20.0))
                .ml(px(3.0))
                .px(px(4.0))
                .rounded(px(5.0))
                .bg(rgb(theme::p().field))
                .border_1()
                .border_color(rgb(theme::p().text).opacity(0.85))
                .flex()
                .items_center()
                .truncate()
                .text_size(px(10.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(if state.track_name.is_empty() {
                    theme::p().text_faint
                } else {
                    theme::p().text
                }))
                .child(SharedString::from(shown))
                .child(
                    crate::widgets::canvas_of({
                        let slot = state.track_name_bounds.clone();
                        move |bounds, _window, _cx| {
                            if let Ok(mut guard) = slot.lock() {
                                *guard = Some(bounds);
                            }
                        }
                    })
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                ),
        );
    } else if let Some(name) = track.name.as_deref().filter(|name| !name.is_empty()) {
        label_area = label_area.child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(10.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(if off {
                    theme::p().text_faint
                } else {
                    theme::p().text_dim
                }))
                .child(SharedString::from(format!("· {name}"))),
        );
    }
    let mut row = div()
        .h(px(height))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.0))
        .pl(px(14.0))
        .pr(px(6.0))
        .bg(rgb(theme::p().panel))
        .border_b_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(
                move |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
                    this.open_context_menu_core(
                        "track",
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        track_menu_row.clone(),
                    );
                    cx.notify();
                },
            ),
        )
        .child(label_area);
    if is_audio {
        let muted = track.muted;
        let solo = track.solo;
        row = row
            .child(
                crate::tooltip::with_tooltip(
                    widgets::mini_key(MiniKeyContent::Letter("M", muted))
                        .id(SharedString::from(format!("track-m-{track_id}")))
                        .when(!muted, |key| key.hover(widgets::hover_bg)),
                    i18n::t(Key::InspectorMute),
                )
                .on_click(cx.listener(
                    move |this: &mut Workspace, _: &ClickEvent, _window, cx| {
                        this.track_switch_core(
                            track_id,
                            editroom_editor::TrackSwitch::Muted,
                            !muted,
                        );
                        cx.notify();
                    },
                )),
            )
            .child(
                crate::tooltip::with_tooltip(
                    widgets::mini_key(MiniKeyContent::Letter("S", solo))
                        .id(SharedString::from(format!("track-s-{track_id}")))
                        .when(!solo, |key| key.hover(widgets::hover_bg)),
                    i18n::t(Key::InspectorSolo),
                )
                .on_click(cx.listener(
                    move |this: &mut Workspace, _: &ClickEvent, _window, cx| {
                        this.track_switch_core(track_id, editroom_editor::TrackSwitch::Solo, !solo);
                        cx.notify();
                    },
                )),
            );
    } else {
        let hidden = track.hidden;
        row = row.child(
            crate::tooltip::with_tooltip(
                widgets::mini_key(MiniKeyContent::Icon(Icon::Eye, hidden))
                    .id(SharedString::from(format!("track-eye-{track_id}")))
                    .when(!hidden, |key| key.hover(widgets::hover_bg)),
                i18n::t(if hidden {
                    Key::TooltipShow
                } else {
                    Key::TooltipHide
                }),
            )
            .on_click(cx.listener(
                move |this: &mut Workspace, _: &ClickEvent, _window, cx| {
                    this.track_switch_core(track_id, editroom_editor::TrackSwitch::Hidden, !hidden);
                    cx.notify();
                },
            )),
        );
    }
    let locked = track.locked;
    row = row.child(
        crate::tooltip::with_tooltip(
            widgets::mini_key(MiniKeyContent::Icon(Icon::Lock, locked))
                .id(SharedString::from(format!("track-lock-{track_id}")))
                .when(!locked, |key| key.hover(widgets::hover_bg)),
            i18n::t(if locked {
                Key::TooltipUnlock
            } else {
                Key::InspectorLock
            }),
        )
        .on_click(
            cx.listener(move |this: &mut Workspace, _: &ClickEvent, _window, cx| {
                this.track_switch_core(track_id, editroom_editor::TrackSwitch::Locked, !locked);
                cx.notify();
            }),
        ),
    );
    if is_audio {
        let preview_db = state
            .track_gain_preview
            .and_then(|preview| (preview.track == track_id).then_some(preview.gain_db as f32));
        let shown_db = preview_db.unwrap_or(track.gain_db);
        let start_db = track.gain_db as f64;
        // A click on the pill turns it into a centred text field (original
        // `GainPill` tapping): same 46×22 pill, highlighted border, the
        // typed text with a cursor bar.
        let editing = state.text_focus == TextFocus::TrackGain
            && state
                .track_gain_edit
                .as_ref()
                .is_some_and(|(editing_track, _)| *editing_track == track_id);
        let pill = if editing {
            let text = state
                .track_gain_edit
                .as_ref()
                .map(|(_, text)| format!("{text}|"))
                .unwrap_or_default();
            widgets::gain_pill(&text)
                .bg(rgb(theme::p().raised))
                .border_color(rgb(theme::p().text).opacity(0.85))
                .text_color(rgb(theme::p().text))
        } else {
            let gain = format_gain_pill(shown_db);
            widgets::gain_pill(&gain).text_color(rgb(if shown_db.abs() > 0.05 {
                theme::p().text
            } else {
                theme::p().text_dim
            }))
        };
        row = row
            .child(
                pill.id(SharedString::from(format!("track-gain-{track_id}")))
                    .cursor(if editing {
                        CursorStyle::IBeam
                    } else {
                        CursorStyle::ResizeLeftRight
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(
                            move |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
                                if editing {
                                    // Keep the keyboard in the field: the root's
                                    // click-elsewhere blur must not commit it.
                                    cx.stop_propagation();
                                    return;
                                }
                                this.track_gain_down(
                                    track_id,
                                    start_db,
                                    f32::from(event.position.x),
                                    cx,
                                );
                            },
                        ),
                    ),
            )
            .child(div().pl(px(3.0)).child(widgets::header_meter(5, 13)));
    }
    row
}

/// The divider band between the video and audio zones: the lanes' 9 pt
/// band (`VIDEO_AUDIO_DIVIDER_HEIGHT`), lane-coloured with its hairline
/// along the bottom inside the band, like `lanes.rs` draws it.
fn divider_band(height: f32) -> impl IntoElement {
    div()
        .h(px(height))
        .flex_none()
        .bg(rgb(theme::p().lane))
        .border_b_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
}

/// The whole column, stacked in the same order and at the same offsets as
/// the lanes canvas: `geometry::header_cells` derives every cell's top and
/// height from the lanes' `YLayout` (the ruler row above this column is
/// `body`'s own corner + ruler, so the column starts at content y 0). Cells
/// are `flex_none` and the column clips overflow, so a fixed-height cell is
/// never squeezed off its lane.
pub fn track_header_column(
    tracks: &[TrackView],
    captions: &CaptionsView,
    state: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let mut col = div()
        .w(px(theme::TRACK_HEADER_WIDTH))
        .flex_none()
        .h_full()
        .bg(rgb(theme::p().bg))
        .border_r_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .flex_col()
        .overflow_hidden();
    for cell in
        crate::timeline::geometry::header_cells(tracks, captions.present, theme::TRACK_ROW_HEIGHT)
    {
        let element: gpui::AnyElement = match cell.kind {
            HeaderCellKind::Caption => {
                caption_header(captions, state, cell.height, cx).into_any_element()
            }
            HeaderCellKind::AddVideo => add_zone(
                i18n::t(Key::TimelineAddVideo),
                crate::content::add_track_command(false),
                "track-add-video",
                cell.height,
                cx,
            )
            .into_any_element(),
            HeaderCellKind::Track(index) => match tracks.get(index) {
                Some(track) => {
                    track_header(track, tracks, state, cell.height, cx).into_any_element()
                }
                None => continue,
            },
            HeaderCellKind::Divider => divider_band(cell.height).into_any_element(),
            HeaderCellKind::AddAudio => add_zone(
                i18n::t(Key::TimelineAddAudio),
                crate::content::add_track_command(true),
                "track-add-audio",
                cell.height,
                cx,
            )
            .into_any_element(),
        };
        col = col.child(element);
    }
    col
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::TrackId;

    fn track(id: TrackId, kind: TrackKind, label: &str) -> TrackView {
        TrackView {
            id,
            kind,
            label: label.into(),
            name: None,
            hidden: false,
            locked: false,
            muted: false,
            solo: false,
            gain_db: 0.0,
            duck_under: None,
            duck_db: -12.0,
            ducks_under: false,
        }
    }

    fn entry<'a>(items: &'a [MenuItem], id: &str) -> &'a MenuEntry {
        items
            .iter()
            .find_map(|item| match item {
                MenuItem::Entry(entry) if entry.id == id => Some(entry),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no entry {id}"))
    }

    fn ids(items: &[MenuItem]) -> Vec<&str> {
        items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry.id.as_str()),
                MenuItem::Separator => None,
            })
            .collect()
    }

    #[test]
    fn caption_menu_offers_show_hide_and_delete_track() {
        let hide = caption_menu_items(false);
        assert_eq!(ids(&hide), ["caption-hidden", "caption-delete-track"]);
        assert_eq!(
            entry(&hide, "caption-hidden").label,
            i18n::t(Key::MenuHideCaptions)
        );
        assert_eq!(
            entry(&hide, "caption-hidden").action,
            Some(UiAction::CaptionHidden(true))
        );
        assert_eq!(
            entry(&hide, "caption-delete-track").action,
            Some(UiAction::CaptionRemoveTrack)
        );
        let show = caption_menu_items(true);
        assert_eq!(
            entry(&show, "caption-hidden").label,
            i18n::t(Key::MenuShowCaptions)
        );
        assert_eq!(
            entry(&show, "caption-hidden").action,
            Some(UiAction::CaptionHidden(false))
        );
    }

    #[test]
    fn video_track_menu_has_rename_add_and_delete() {
        let mut v1 = track(1, TrackKind::Video, "V1");
        let v2 = track(2, TrackKind::Video, "V2");
        let a1 = track(3, TrackKind::Audio, "A1");
        let tracks = vec![v2.clone(), v1.clone(), a1.clone()];
        let menu = track_menu_items(&v1, &tracks);
        assert_eq!(ids(&menu), ["rename", "add-video", "add-audio", "delete"]);
        assert_eq!(
            entry(&menu, "rename").label,
            i18n::t(Key::MenuNameTrack),
            "unnamed track offers Name Track…"
        );
        assert_eq!(
            entry(&menu, "rename").action,
            Some(UiAction::StartRenameTrack(1))
        );
        assert_eq!(
            entry(&menu, "add-video").action,
            Some(UiAction::Command("addVideoTrack"))
        );
        assert_eq!(
            entry(&menu, "add-audio").action,
            Some(UiAction::Command("addAudioTrack"))
        );
        assert_eq!(
            entry(&menu, "delete").action,
            Some(UiAction::DeleteTrack(1))
        );

        // A named track offers Rename Track… and Clear Name.
        v1.name = Some("B-roll".into());
        let menu = track_menu_items(&v1, &tracks);
        assert_eq!(entry(&menu, "rename").label, i18n::t(Key::MenuRenameTrack));
        assert_eq!(
            entry(&menu, "clear-name").action,
            Some(UiAction::ClearTrackName(1))
        );

        // The only video track cannot be deleted.
        let solo_video = vec![v1.clone(), a1.clone()];
        let menu = track_menu_items(&v1, &solo_video);
        assert!(!ids(&menu).contains(&"delete"));
    }

    #[test]
    fn audio_track_menu_has_the_duck_submenu_with_check_marks() {
        let a1 = track(3, TrackKind::Audio, "A1");
        let mut a2 = track(4, TrackKind::Audio, "A2");
        let v1 = track(1, TrackKind::Video, "V1");
        a2.name = Some("Music".into());
        a2.duck_under = Some(3);
        a2.duck_db = -18.0;
        let mut a1_named = a1.clone();
        a1_named.name = Some("Voice".into());
        let tracks = vec![v1.clone(), a1_named, a2.clone()];
        let menu = track_menu_items(&a2, &tracks);
        assert_eq!(
            ids(&menu),
            [
                "rename",
                "clear-name",
                "duck",
                "add-video",
                "add-audio",
                "delete"
            ],
            "the named track also offers Clear Name"
        );
        let duck = entry(&menu, "duck");
        assert_eq!(duck.label, i18n::t(Key::MenuDuckUnder));
        let sub: Vec<&MenuEntry> = duck
            .submenu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry),
                MenuItem::Separator => None,
            })
            .collect();
        // None, the other audio track ("A1  Voice"), then Down 6/12/18/24 dB.
        assert_eq!(sub.len(), 6);
        assert_eq!(sub[0].id, "duck-none");
        assert!(!sub[0].checked);
        assert_eq!(
            sub[0].action,
            Some(UiAction::DuckTrack {
                track: 4,
                under: None
            })
        );
        assert_eq!(sub[1].id, "duck-under-3");
        assert_eq!(sub[1].label, "A1  Voice");
        assert!(sub[1].checked, "A2 ducks under A1");
        assert_eq!(
            sub[1].action,
            Some(UiAction::DuckTrack {
                track: 4,
                under: Some(3)
            })
        );
        let labels: Vec<String> = sub[2..].iter().map(|e| e.label.clone()).collect();
        assert_eq!(
            labels,
            ["Down 6 dB", "Down 12 dB", "Down 18 dB", "Down 24 dB"]
        );
        assert!(sub[4].checked, "18 dB is the current amount");
        assert!(!sub[2].checked && !sub[3].checked && !sub[5].checked);
        assert_eq!(
            sub[3].action,
            Some(UiAction::DuckAmount {
                track: 4,
                db: -12.0
            })
        );
        // Only one audio track: the submenu has None + the four amounts.
        let alone = track_menu_items(&a1, &[v1, a1.clone()]);
        let duck = entry(&alone, "duck");
        let entries: Vec<&MenuEntry> = duck
            .submenu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(entries.len(), 5);
        assert!(entries[0].checked, "no duck target is the default");
    }
    #[test]
    fn caption_row_menu_offers_block_items_and_track_items() {
        let menu = caption_block_menu_items("b1", Some(7), false, 1);
        let entries: Vec<&MenuEntry> = menu
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry(entry) => Some(entry),
                MenuItem::Separator => None,
            })
            .collect();
        assert_eq!(
            entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            vec![
                "caption-edit",
                "caption-delete",
                "caption-remove-clip",
                "caption-hidden",
                "caption-delete-track"
            ]
        );
        assert_eq!(entries[0].label, i18n::t(Key::MenuEditCaption));
        assert_eq!(
            entries[0].action,
            Some(UiAction::CaptionEditBlock("b1".to_string()))
        );
        assert_eq!(entries[1].label, i18n::t(Key::MenuDeleteCaption));
        assert_eq!(entries[1].action, Some(UiAction::CaptionDeleteSelected));
        assert_eq!(entries[2].label, i18n::t(Key::MenuRemoveCaptionsFromClip));
        assert_eq!(entries[2].action, Some(UiAction::CaptionRemoveFromClip(7)));
        assert_eq!(entries[3].label, i18n::t(Key::MenuHideCaptions));
        assert_eq!(entries[4].action, Some(UiAction::CaptionRemoveTrack));
        assert_eq!(
            menu.iter()
                .filter(|item| matches!(item, MenuItem::Separator))
                .count(),
            1,
            "one separator after the block items, then both track items"
        );
        assert!(matches!(menu[3], MenuItem::Separator));
        assert!(matches!(menu[4], MenuItem::Entry(ref e) if e.id == "caption-hidden"));
        assert!(matches!(menu[5], MenuItem::Entry(ref e) if e.id == "caption-delete-track"));
        // Several picked blocks: the Delete label turns plural; a hidden
        // track offers Show Captions.
        let plural = caption_block_menu_items("b1", Some(7), true, 2);
        let delete = entry(&plural, "caption-delete");
        assert_eq!(delete.label, i18n::t(Key::MenuDeleteCaptions));
        assert_eq!(
            entry(&plural, "caption-hidden").label,
            i18n::t(Key::MenuShowCaptions)
        );
        // Without a clip id the Remove Captions from Clip entry is omitted.
        let no_clip = caption_block_menu_items("b1", None, false, 1);
        assert!(!ids(&no_clip).contains(&"caption-remove-clip"));
    }
}

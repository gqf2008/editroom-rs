//! The track headers' 176pt column: the corner above (level with the ruler),
//! the + Video / + Audio zones, and one header per track with its keys —
//! eye and lock for video, M / S / lock, gain pill and meter for audio
//! (TrackHeaders / TrackHeader, TimelinePanel.swift:470–753).

use gpui::{
    ClickEvent, Context, CursorStyle, MouseButton, MouseDownEvent, SharedString, div, prelude::*,
    px,
};

use crate::content::{UiAction, Workspace, action_listener};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::state::{TextFocus, UiState};
use crate::theme;
use crate::view_model::{TrackKind, TrackView};
use crate::widgets::{self, MiniKeyContent};

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// Corner cell level with the ruler: panel fill, hairline under.
fn corner() -> impl IntoElement {
    div()
        .h(px(theme::RULER_HEIGHT))
        .bg(rgb(theme::p().panel))
        .border_b_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
}

/// A "+ Video" / "+ Audio" drop zone: 26pt, faint label, hairline under.
/// A click runs its Add Track command (`TimelinePanel.swift:470–525`,
/// `AddTrackButton` → `model.addTrack(.video/.audio)`).
fn add_zone(
    label: &'static str,
    command: &'static str,
    id: &'static str,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(theme::TRACK_ZONE_HEIGHT + 1.0))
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

/// One track's header cell: 56pt + hairline (mock `.head` h56). The M / S /
/// eye / lock keys toggle their switch (`TimelinePanel.swift:606–742`); the
/// gain pill drags sideways to change the track's level (`GainPill`).
fn track_header(
    track: &TrackView,
    state: &UiState,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let off = track.locked || track.hidden;
    let is_audio = track.kind == TrackKind::Audio;
    let track_id = track.id;
    let mut row = div()
        .h(px(theme::TRACK_ROW_HEIGHT + 1.0))
        .flex()
        .items_center()
        .gap(px(3.0))
        .pl(px(14.0))
        .pr(px(6.0))
        .bg(rgb(theme::p().panel))
        .border_b_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .child(
            div()
                .w(px(24.0))
                .text_size(px(11.5))
                .font_family(theme::MONO)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if off {
                    rgb(theme::p().text_faint)
                } else {
                    rgb(theme::p().text)
                })
                .child(SharedString::from(track.label.clone())),
        );
    if track.ducks_under {
        row = row.child(crate::icons::icon(
            Icon::ArrowDown,
            9.0,
            rgb(theme::p().accent),
        ));
    }
    if is_audio {
        let muted = track.muted;
        let solo = track.solo;
        row = row
            .child(
                widgets::mini_key(MiniKeyContent::Letter("M", muted))
                    .id(SharedString::from(format!("track-m-{track_id}")))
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
                widgets::mini_key(MiniKeyContent::Letter("S", solo))
                    .id(SharedString::from(format!("track-s-{track_id}")))
                    .on_click(cx.listener(
                        move |this: &mut Workspace, _: &ClickEvent, _window, cx| {
                            this.track_switch_core(
                                track_id,
                                editroom_editor::TrackSwitch::Solo,
                                !solo,
                            );
                            cx.notify();
                        },
                    )),
            );
    } else {
        let hidden = track.hidden;
        row = row.child(
            widgets::mini_key(MiniKeyContent::Icon(Icon::Eye, hidden))
                .id(SharedString::from(format!("track-eye-{track_id}")))
                .on_click(
                    cx.listener(move |this: &mut Workspace, _: &ClickEvent, _window, cx| {
                        this.track_switch_core(
                            track_id,
                            editroom_editor::TrackSwitch::Hidden,
                            !hidden,
                        );
                        cx.notify();
                    }),
                ),
        );
    }
    let locked = track.locked;
    row = row.child(
        widgets::mini_key(MiniKeyContent::Icon(Icon::Lock, locked))
            .id(SharedString::from(format!("track-lock-{track_id}")))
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
            .child(div().flex_1())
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
    } else {
        row = row.child(div().flex_1());
    }
    row
}

/// The 10pt divider band between the video and audio zones (9pt fill + its
/// hairline).
fn divider_band() -> impl IntoElement {
    div()
        .h(px(theme::TRACK_DIVIDER + 1.0))
        .bg(rgb(theme::p().lane))
        .border_b_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
}

/// The whole column, stacked in the same order the lanes canvas draws its
/// bands: corner, + Video, V2…, divider, A1…, + Audio.
pub fn track_header_column(
    tracks: &[TrackView],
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
        .overflow_hidden()
        .child(corner())
        .child(add_zone(
            i18n::t(Key::TimelineAddVideo),
            crate::content::add_track_command(false),
            "track-add-video",
            cx,
        ));
    let mut divider_drawn = false;
    for track in tracks {
        if track.kind == TrackKind::Audio && !divider_drawn {
            col = col.child(divider_band());
            divider_drawn = true;
        }
        col = col.child(track_header(track, state, cx));
    }
    if !divider_drawn {
        col = col.child(divider_band());
    }
    col.child(add_zone(
        i18n::t(Key::TimelineAddAudio),
        crate::content::add_track_command(true),
        "track-add-audio",
        cx,
    ))
}

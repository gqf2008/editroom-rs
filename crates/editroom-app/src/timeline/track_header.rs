//! The track headers' 176pt column: the corner above (level with the ruler),
//! the + Video / + Audio zones, and one header per track with its keys —
//! eye and lock for video, M / S / lock, gain pill and meter for audio
//! (TrackHeaders / TrackHeader, TimelinePanel.swift:470–753).

use gpui::{SharedString, div, prelude::*, px};

use crate::i18n::{self, Key};
use crate::icons::Icon;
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
fn add_zone(label: &'static str) -> impl IntoElement {
    div()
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
}

/// One track's header cell: 56pt + hairline (mock `.head` h56).
fn track_header(track: &TrackView) -> impl IntoElement {
    let off = track.locked || track.hidden;
    let is_audio = track.kind == TrackKind::Audio;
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
        row = row
            .child(widgets::mini_key(MiniKeyContent::Letter("M", track.muted)))
            .child(widgets::mini_key(MiniKeyContent::Letter("S", track.solo)));
    } else {
        row = row.child(widgets::mini_key(MiniKeyContent::Icon(
            Icon::Eye,
            track.hidden,
        )));
    }
    row = row.child(widgets::mini_key(MiniKeyContent::Icon(
        Icon::Lock,
        track.locked,
    )));
    if is_audio {
        let gain = if track.gain_db < 0.0 {
            format!("−{:.1}", -track.gain_db)
        } else {
            format!("{:.1}", track.gain_db)
        };
        row = row
            .child(div().flex_1())
            .child(widgets::gain_pill(&gain))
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
pub fn track_header_column(tracks: &[TrackView]) -> gpui::Div {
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
        .child(add_zone(i18n::t(Key::TimelineAddVideo)));
    let mut divider_drawn = false;
    for track in tracks {
        if track.kind == TrackKind::Audio && !divider_drawn {
            col = col.child(divider_band());
            divider_drawn = true;
        }
        col = col.child(track_header(track));
    }
    if !divider_drawn {
        col = col.child(divider_band());
    }
    col.child(add_zone(i18n::t(Key::TimelineAddAudio)))
}

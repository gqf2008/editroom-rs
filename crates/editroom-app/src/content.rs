//! The window's layout: the title bar (one tab + Export), the upper row
//! (media · viewer · inspector), the separators, and the timeline panel
//! below — ContentView.swift:15–55 with the mock's sizes.

use gpui::{div, prelude::*, px};

use gpui::Global;

use crate::backend::BackendHandle;
use crate::state::UiState;
use crate::theme;
use crate::view_model::WorkspaceView;
use crate::{inspector, library, preview, timeline, widgets};

/// The backend handle as an app global, so the capture path can poll `ready`
/// without reaching through the view tree (only read under the evidence
/// feature, which is where capture runs).
#[cfg_attr(not(feature = "evidence"), allow(dead_code))]
pub struct ShellGlobal {
    pub backend: BackendHandle,
}

impl Global for ShellGlobal {}

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// The root view's state. It pulls from the backend each render and lays out
/// the whole window.
pub struct Workspace {
    pub backend: BackendHandle,
    pub ui: UiState,
}

impl Render for Workspace {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let snapshot: WorkspaceView = self.backend.snapshot();

        div()
            .id("workspace")
            .size_full()
            .bg(rgb(theme::DARK.bg))
            .text_color(rgb(theme::DARK.text))
            .font_family(theme::SANS)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(title_bar())
            .child(upper_row(&snapshot, &mut self.ui))
            .child(horizontal_splitter(&mut self.ui))
            .child(timeline::timeline_panel(
                &snapshot.timeline,
                &self.ui,
                snapshot.transport.position,
            ))
    }
}

/// The 52pt title bar we draw ourselves (the window is opened with a
/// transparent title bar and the native titlebar/traffic lights are hidden;
/// we draw the three window dots). The app name is centred on the *window*
/// (the native unified toolbar centres the window title there: the
/// reference's "Editroom" centre sits at x = W/2), so it is an overlay at the
/// bar's centre rather than a flex item between the side groups (which would
/// put it off-centre by half the difference of the two groups' widths).
fn title_bar() -> impl IntoElement {
    div()
        .h(px(theme::TITLEBAR_HEIGHT))
        .flex_none()
        .relative()
        .bg(rgb(theme::DARK.panel))
        .border_b_1()
        .border_color(rgb(theme::HAIRLINE_SOLID))
        .flex()
        .items_center()
        .pl(px(16.0))
        .pr(px(12.0))
        .gap(px(14.0))
        // The window buttons, drawn in place of the native ones (the native
        // titlebar is hidden at window creation).
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .pr(px(10.0))
                .child(traffic_light(0xFF5F57))
                .child(traffic_light(0xFEBC2E))
                .child(traffic_light(0x28C840)),
        )
        .child(div().flex_1())
        .child(
            // The Magic pill: wand + label in a grey capsule.
            div()
                .h(px(28.0))
                .px(px(12.0))
                .mr(px(8.0))
                .rounded_full()
                .bg(rgb(theme::DARK.button))
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(crate::icons::icon(
                    crate::icons::Icon::Wand,
                    12.0,
                    rgb(theme::DARK.text_dim),
                ))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::DARK.text))
                        .child("Magic"),
                ),
        )
        .child(widgets::pill_prominent("Export"))
        .child(
            // Centred on the window, not on the space left between the
            // traffic lights and the right-hand pills.
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(theme::TITLEBAR_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child("Editroom"),
                ),
        )
}

/// One 12px window-button dot, in the macOS colors.
fn traffic_light(color: u32) -> impl IntoElement {
    div().size(px(12.0)).rounded_full().bg(rgb(color))
}

/// The upper row: media · splitter · viewer · hairline · inspector. Each
/// boundary is one 1pt line: the library and inspector panels carry no
/// border of their own (ContentView: Splitter after the library, Hairline
/// before the inspector) so a line is never drawn twice.
fn upper_row(snapshot: &WorkspaceView, ui: &mut UiState) -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(library::library_panel(
            &snapshot.library,
            &ui.search,
            ui.library_width,
        ))
        .child(vertical_splitter())
        .child(preview::preview_panel(&snapshot.transport, snapshot.empty))
        .child(widgets::hairline_v())
        .child(inspector::inspector_panel(
            &snapshot.inspector,
            snapshot.empty,
        ))
}

/// The vertical splitter between Media and the viewer: a 1pt line this stage
/// (dragging lands with the interactions). `Splitter(vertical: true)` in the
/// original, filled with `Theme.stroke`.
fn vertical_splitter() -> impl IntoElement {
    div()
        .w(px(1.0))
        .h_full()
        .bg(theme::ink(theme::DARK.stroke_alpha))
}

/// The horizontal splitter between the upper row and the timeline.
fn horizontal_splitter(_ui: &mut UiState) -> impl IntoElement {
    div().h(px(1.0)).w_full().bg(rgb(theme::HAIRLINE_SOLID))
}

// Splitter drag and the panel-size setters on `UiState` land with the
// interactions; the setters are already here (`set_library_width`,
// `set_timeline_height`) so the drag handlers only call them.

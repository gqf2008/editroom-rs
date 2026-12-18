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

/// The 44pt title bar we draw ourselves (the window is opened with a
/// transparent title bar; the traffic lights overlay the left padding).
fn title_bar() -> impl IntoElement {
    div()
        .h(px(theme::TITLEBAR_HEIGHT))
        .flex_none()
        .bg(rgb(theme::DARK.panel))
        .border_b_1()
        .border_color(rgb(theme::HAIRLINE_SOLID))
        .flex()
        .items_center()
        .pl(px(16.0))
        .pr(px(12.0))
        .gap(px(14.0))
        // The window buttons, drawn in place of the native ones (moving the
        // real ones needs a window-server round trip that stalls a locked
        // session).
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
            div()
                .text_size(px(12.5))
                .text_color(rgb(theme::DARK.text_dim))
                .child("Editroom"),
        )
        .child(div().flex_1())
        // One tab, capsule-shaped, its name in text colour and the save
        // status dim after it (TabItem, single tab: no fill).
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
}

/// One 12px window-button dot, in the macOS colors.
fn traffic_light(color: u32) -> impl IntoElement {
    div().size(px(12.0)).rounded_full().bg(rgb(color))
}

/// The upper row: media · splitter · viewer · hairline · inspector.
fn upper_row(snapshot: &WorkspaceView, ui: &mut UiState) -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(library::library_panel(&snapshot.library, &ui.search))
        .child(vertical_splitter())
        .child(preview::preview_panel(&snapshot.transport, snapshot.empty))
        .child(widgets::hairline_v())
        .child(inspector::inspector_panel(
            &snapshot.inspector,
            snapshot.empty,
        ))
}

/// The vertical splitter between Media and the viewer: a 1pt line this stage
/// (dragging lands with the interactions).
fn vertical_splitter() -> impl IntoElement {
    div().w(px(1.0)).h_full().bg(rgb(theme::HAIRLINE_SOLID))
}

/// The horizontal splitter between the upper row and the timeline.
fn horizontal_splitter(_ui: &mut UiState) -> impl IntoElement {
    div().h(px(1.0)).w_full().bg(rgb(theme::HAIRLINE_SOLID))
}

// Splitter drag and the panel-size setters on `UiState` land with the
// interactions; the setters are already here (`set_library_width`,
// `set_timeline_height`) so the drag handlers only call them.

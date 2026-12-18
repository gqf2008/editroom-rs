//! The side panels added in Wave 2: content Search / Transcript, Magic,
//! Settings and the MCP status/hint. One floating card over the workspace,
//! closed by the same title-bar button (or its Close button).

use gpui::{Context, SharedString, div, prelude::*, px};

use crate::content::{UiAction, Workspace, action_listener};
use crate::state::{Panel, TextFocus, UiState};
use crate::theme;
use crate::view_model::WorkspaceView;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

pub fn panel_overlay(view: &WorkspaceView, ui: &UiState, cx: &mut Context<Workspace>) -> gpui::Div {
    let title = match ui.panel {
        Panel::Search => "Search & Transcripts",
        Panel::Magic => "Magic",
        Panel::Settings => "Settings",
        Panel::Mcp => "MCP Server",
        Panel::None => "",
    };
    let body: gpui::AnyElement = match ui.panel {
        Panel::Search => search_panel(view, ui, cx).into_any_element(),
        Panel::Magic => magic_panel(view, ui, cx).into_any_element(),
        Panel::Settings => settings_panel(cx).into_any_element(),
        Panel::Mcp => mcp_panel(cx).into_any_element(),
        Panel::None => div().into_any_element(),
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(680.0))
                .max_h(px(620.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::DARK.panel))
                .border_1()
                .border_color(theme::ink(theme::DARK.stroke_alpha))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .id("panel-close")
                                .h(px(26.0))
                                .px(px(12.0))
                                .rounded(px(6.0))
                                .bg(rgb(theme::DARK.button))
                                .text_size(px(11.0))
                                .text_color(rgb(theme::DARK.text))
                                .flex()
                                .items_center()
                                .child("Close")
                                .on_click(action_listener(cx, UiAction::TogglePanel(ui.panel))),
                        ),
                )
                .child(body),
        )
}

fn label(text: &str) -> gpui::Div {
    div()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::DARK.text_dim))
        .child(SharedString::from(text.to_string()))
}

fn text_line(text: &str, dim: bool) -> gpui::Div {
    div()
        .text_size(px(11.0))
        .text_color(rgb(if dim {
            theme::DARK.text_dim
        } else {
            theme::DARK.text
        }))
        .child(SharedString::from(text.to_string()))
}

fn button(
    label: &'static str,
    id: &'static str,
    action: UiAction,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(26.0))
        .px(px(12.0))
        .rounded(px(6.0))
        .bg(rgb(theme::DARK.button))
        .text_size(px(11.0))
        .text_color(rgb(theme::DARK.text))
        .flex()
        .items_center()
        .child(label)
        .on_click(action_listener(cx, action))
}

fn search_panel(
    view: &WorkspaceView,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let s = &view.search;
    let mut list = div()
        .id("search-results")
        .flex()
        .flex_col()
        .gap(px(6.0))
        .max_h(px(420.0))
        .overflow_hidden();
    list = list.child(label("QUERY (type in the Media search box)"));
    list = list.child(
        div()
            .id("search-panel-query")
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .bg(rgb(theme::DARK.field))
            .flex()
            .items_center()
            .text_size(px(11.5))
            .text_color(rgb(theme::DARK.text))
            .child(SharedString::from(if ui.search.is_empty() {
                "Search media…".to_string()
            } else if ui.text_focus == TextFocus::Search {
                format!("{}|", ui.search)
            } else {
                ui.search.clone()
            }))
            .on_click(action_listener(cx, UiAction::Focus(TextFocus::Search))),
    );
    list = list.child(
        div()
            .text_size(px(10.5))
            .text_color(rgb(if s.degraded {
                theme::SNAP
            } else {
                theme::DARK.text_dim
            }))
            .child(SharedString::from(format!(
                "Search: {} · tags searched: {} · transcript searched: {} · {}",
                if s.degraded { "degraded" } else { "full" },
                s.searched_tags,
                s.searched_transcript,
                s.reason.clone().unwrap_or_default()
            ))),
    );
    list = list.child(text_line(
        &format!("Transcription: {}", s.transcript_status),
        true,
    ));
    if s.query.is_empty() {
        list = list.child(text_line(
            "Type in the Media panel's search box: names, metadata and cached transcripts are searched (content tags need a local tag model, which is not bundled).",
            true,
        ));
    } else if s.hits.is_empty() {
        list = list.child(text_line("No matches.", true));
    } else {
        for (hit_index, hit) in s.hits.iter().enumerate() {
            let mut row = div()
                .id(SharedString::from(format!("search-hit-{hit_index}")))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p(px(6.0))
                .rounded(px(6.0))
                .bg(rgb(theme::DARK.field))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::DARK.text))
                        .child(SharedString::from(hit.name.clone())),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child(SharedString::from(format!(
                            "sources: {} · score {:.2}{}",
                            hit.sources.join("+"),
                            hit.score,
                            hit.snippet
                                .as_ref()
                                .map(|sn| format!(" · “{sn}”"))
                                .unwrap_or_default()
                        ))),
                );
            if let Some(id) = hit.asset_id {
                row = row.on_click(action_listener(cx, UiAction::SearchSelect(id)));
            }
            list = list.child(row);
        }
    }
    list.into_any_element()
}

fn magic_panel(view: &WorkspaceView, ui: &UiState, cx: &mut Context<Workspace>) -> gpui::Div {
    let m = &view.magic;
    let prompt_text = if ui.text_focus == TextFocus::MagicPrompt {
        format!("{}|", ui.magic_prompt)
    } else if ui.magic_prompt.is_empty() {
        "Describe what to change (e.g. trim to 4 seconds, add a title, tighten)".to_string()
    } else {
        ui.magic_prompt.clone()
    };
    let mut panel = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(label("PROMPT"))
        .child(
            div()
                .id("magic-prompt")
                .h(px(34.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(rgb(theme::DARK.field))
                .border_1()
                .border_color(if ui.text_focus == TextFocus::MagicPrompt {
                    rgb(theme::DARK.accent)
                } else {
                    theme::ink(theme::DARK.stroke_alpha)
                })
                .flex()
                .items_center()
                .text_size(px(11.5))
                .text_color(rgb(theme::DARK.text))
                .child(SharedString::from(prompt_text))
                .on_click(action_listener(cx, UiAction::Focus(TextFocus::MagicPrompt))),
        )
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .child(button("Plan", "magic-plan", UiAction::MagicPlan, cx))
                .when(m.can_apply, |row| {
                    row.child(button(
                        "Confirm Apply",
                        "magic-apply",
                        UiAction::MagicApply,
                        cx,
                    ))
                })
                .child(button("Cancel", "magic-cancel", UiAction::MagicCancel, cx))
                .child(text_line(
                    &format!(
                        "Provider: {}",
                        if m.provider.is_empty() {
                            "Local rules (default)"
                        } else {
                            &m.provider
                        }
                    ),
                    true,
                )),
        )
        .child(label("PROVIDERS"));
    let _ = ui;
    for (index, (name, available, status)) in m.providers.iter().enumerate() {
        // Provider rows are status only: the local rule planner is the only
        // planner the app calls (remote providers stay off unless configured;
        // selecting a row here would not change planning, so there is no
        // click handler and unavailable rows are dimmed).
        panel = panel.child(
            div()
                .id(SharedString::from(format!("magic-provider-{index}")))
                .flex()
                .items_center()
                .gap(px(6.0))
                .when(!*available, |row| row.opacity(0.5))
                .child(text_line(
                    &format!(
                        "{} {} {} — {}",
                        if *available { "●" } else { "○" },
                        name,
                        if *available { "ready" } else { "off" },
                        status.as_str()
                    ),
                    !*available,
                )),
        );
    }
    panel = panel.child(text_line(
        "Privacy: the local rule planner is deterministic and offline; remote OpenAI-compatible / Anthropic providers are OFF unless configured with your own endpoint/key in the environment (no key is stored here, and the app never calls a paid service on its own).",
        true,
    ));
    if m.planned && !m.lines.is_empty() {
        panel = panel.child(label("PREVIEW (CONFIRM TO APPLY)"));
        for line in &m.lines {
            panel = panel.child(text_line(line, false));
        }
    } else if let Some(summary) = &m.summary {
        panel = panel.child(text_line(summary, true));
    }
    if let Some(applied) = &m.applied {
        panel = panel.child(text_line(applied, false));
    }
    if let Some(error) = &m.error {
        panel = panel.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme::ALERT))
                .child(SharedString::from(error.clone())),
        );
    }
    if !m.history.is_empty() {
        panel = panel.child(label("RECENT PROMPTS"));
        for line in &m.history {
            panel = panel.child(text_line(&format!("· {line}"), true));
        }
    }
    panel
}

fn settings_panel(cx: &mut Context<Workspace>) -> gpui::Div {
    let mut panel = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(label("KEYBOARD SHORTCUTS (shared command table)"));
    for spec in editroom_editor::commands::commands() {
        if spec.shortcuts.is_empty() {
            continue;
        }
        panel = panel.child(text_line(
            &format!("{} — {}", spec.title, spec.shortcuts.join(", ")),
            true,
        ));
    }
    panel = panel
        .child(label("APPEARANCE"))
        .child(text_line("Theme: Editroom Dark (the only theme shipped in this build).", true))
        .child(label("PRIVACY"))
        .child(text_line(
            "Media stays on this machine: decoding, grading, export and search are local. Transcription/ tagging only run a CLI you install yourself (nothing is bundled); Magic defaults to the offline rule planner and remote providers stay off unless configured by you. No telemetry and no network calls.",
            true,
        ))
        .child(label("TERMINAL / PATHS"))
        .child(text_line(
            "Project files are plain .room JSON; exports are written atomically (temp file renamed on success). Logs go to stderr; stdout stays clean.",
            true,
        ))
        .child(button("Close", "settings-close", UiAction::TogglePanel(Panel::Settings), cx));
    panel
}

fn mcp_panel(cx: &mut Context<Workspace>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(label("START THE LOCAL MCP SERVER"))
        .child(text_line(
            "editroom-mcp --http new          # HTTP Streamable MCP on 127.0.0.1:47920 (POST /mcp)",
            false,
        ))
        .child(text_line(
            "editroom-mcp --http <project.room>",
            false,
        ))
        .child(text_line(
            "editroom-mcp --stdio             # newline-delimited JSON-RPC 2.0 on stdin/stdout",
            false,
        ))
        .child(text_line(
            "Endpoint: http://127.0.0.1:47920/mcp · Host/Origin validated (loopback only) · 56 tools (read/edit/trim/grade/transition/export/undo/save). The app itself does not open a socket; start the server from a terminal and point your MCP client at it.",
            true,
        ))
        .child(button("Close", "mcp-close", UiAction::TogglePanel(Panel::Mcp), cx))
}

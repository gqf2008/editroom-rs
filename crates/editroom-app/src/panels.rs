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
        Panel::Settings => settings_panel(ui, cx).into_any_element(),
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
                .bg(rgb(theme::p().panel))
                .border_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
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
                                .bg(rgb(theme::p().button))
                                .text_size(px(11.0))
                                .text_color(rgb(theme::p().text))
                                .flex()
                                .items_center()
                                .child("Close")
                                .on_click(action_listener(cx, UiAction::TogglePanel(ui.panel))),
                        ),
                )
                .child(div().flex_1().min_h_0().flex().flex_col().child(body)),
        )
}

fn label(text: &str) -> gpui::Div {
    div()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::p().text_dim))
        .child(SharedString::from(text.to_string()))
}

fn text_line(text: &str, dim: bool) -> gpui::Div {
    div()
        .text_size(px(11.0))
        .text_color(rgb(if dim {
            theme::p().text_dim
        } else {
            theme::p().text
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
        .bg(rgb(theme::p().button))
        .text_size(px(11.0))
        .text_color(rgb(theme::p().text))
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
            .bg(rgb(theme::p().field))
            .flex()
            .items_center()
            .text_size(px(11.5))
            .text_color(rgb(theme::p().text))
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
                theme::p().text_dim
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
    list = list.child(text_line(&format!("Tagging: {}", s.tagger_status), true));
    if s.total > 0 {
        let progress = if s.analyzing {
            format!(
                "Analysis running: {} of {} asset(s) done (transcribe + tag run in the background)",
                s.analyzed, s.total
            )
        } else {
            format!(
                "Analysis complete: {} of {} asset(s) analysed",
                s.analyzed, s.total
            )
        };
        list = list.child(text_line(&progress, true));
    }
    for note in &s.notes {
        list = list.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::ALERT))
                .child(SharedString::from(format!("Analysis note: {note}"))),
        );
    }
    if s.query.is_empty() {
        list = list.child(text_line(
            "Type in the Media panel's search box: names, metadata, content tags and transcripts are searched. Tags need a local tagger (analysis.taggerCmd or analysis.taggerUrl in the settings file); transcripts need a whisper-compatible CLI (analysis.whisperBin/model). Without them the search degrades and says why above.",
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
                .bg(rgb(theme::p().field))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::p().text))
                        .child(SharedString::from(hit.name.clone())),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme::p().text_dim))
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
                .bg(rgb(theme::p().field))
                .border_1()
                .border_color(if ui.text_focus == TextFocus::MagicPrompt {
                    rgb(theme::p().accent)
                } else {
                    theme::ink(theme::p().stroke_alpha)
                })
                .flex()
                .items_center()
                .text_size(px(11.5))
                .text_color(rgb(theme::p().text))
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
    {
        use editroom_settings::{Settings, keys};
        let snap = Settings::current().snapshot();
        let base = snap.string(keys::magic::BASE_URL);
        let model = snap.string(keys::magic::MODEL);
        panel = panel.child(text_line(
            &format!(
                "Settings (hot reload): remoteEnabled={} · allowInsecureHttp={}",
                snap.bool(keys::magic::REMOTE_ENABLED),
                snap.bool(keys::magic::ALLOW_INSECURE_HTTP),
            ),
            true,
        ));
        panel = panel.child(text_line(
            &format!(
                "baseUrl={} · model={} — edit them in the Settings panel",
                if base.is_empty() {
                    "(official defaults)"
                } else {
                    base.as_str()
                },
                if model.is_empty() {
                    "(provider default)"
                } else {
                    model.as_str()
                },
            ),
            true,
        ));
    }
    for (index, provider) in m.providers.iter().enumerate() {
        let mut header = format!(
            "{} {} [{}] {}",
            if provider.available { "●" } else { "○" },
            provider.name,
            if provider.remote {
                "remote"
            } else {
                "local rules"
            },
            if provider.available { "ready" } else { "off" },
        );
        if provider.requires_key {
            header.push_str(" · key: env only");
        }
        let row = div()
            .id(SharedString::from(format!("magic-provider-{index}")))
            .flex()
            .items_center()
            .gap(px(8.0))
            .when(!provider.available, |row| row.opacity(0.7))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(if provider.available {
                                theme::p().text
                            } else {
                                theme::p().text_dim
                            }))
                            .truncate()
                            .child(SharedString::from(header)),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(theme::p().text_faint))
                            .child(SharedString::from(provider.status.clone())),
                    ),
            )
            .child(
                div().flex_none().child(
                    div()
                        .id(SharedString::from(format!("magic-check-{index}")))
                        .h(px(22.0))
                        .px(px(10.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme::p().button))
                        .text_size(px(10.0))
                        .text_color(rgb(theme::p().text))
                        .flex()
                        .items_center()
                        .child("Check")
                        .on_click(action_listener(
                            cx,
                            UiAction::MagicCheckProvider(provider.name.clone()),
                        )),
                ),
            );
        panel = panel.child(row);
    }
    if let Some(name) = &m.provider_checking {
        panel = panel.child(text_line(&format!("Checking {name}…"), true));
    }
    if let Some((name, ok, message)) = &m.provider_check {
        panel = panel.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(if *ok { theme::p().text } else { theme::ALERT }))
                .child(SharedString::from(format!(
                    "Check {name}: {} — {message}",
                    if *ok { "ok" } else { "error" }
                ))),
        );
    }
    panel = panel.child(text_line(
        "Privacy: the local rule planner is deterministic and offline; remote OpenAI-compatible / Anthropic providers stay OFF unless magic.remoteEnabled is on in the settings file and a key is set in the environment (OPENAI_API_KEY / ANTHROPIC_API_KEY; never stored here or printed). Check validates configuration and, for a local endpoint only, probes its TCP port — it never calls a paid service.",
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

fn settings_metric_canvas(
    metrics: std::sync::Arc<std::sync::Mutex<(f32, f32)>>,
    which: usize,
) -> impl IntoElement {
    crate::widgets::canvas_of(move |bounds, _window, _cx| {
        if let Ok(mut guard) = metrics.lock() {
            let height = f32::from(bounds.size.height);
            if which == 0 {
                guard.0 = height;
            } else {
                guard.1 = height;
            }
        }
    })
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn settings_panel(ui: &UiState, cx: &mut Context<Workspace>) -> gpui::Div {
    use editroom_settings::{Settings, keys};
    let snapshot = Settings::current().snapshot();
    // The card is a fixed height at most: the file header stays visible and
    // the key list (plus credentials/privacy) scrolls inside the remaining
    // space, clamped to the real content height.
    let mut panel = div().flex().flex_col().gap(px(6.0)).flex_1().min_h_0();
    panel = panel
        .child(label("SETTINGS FILE (hot reload)"))
        .child(text_line(&format!("File: {}", snapshot.path.display()), true))
        .child(text_line(
            &format!(
                "Status: {} · stamp {} · origin: file = settings.json, default = built-in default · {} key(s)",
                crate::settings_ui::status_label(snapshot.status),
                snapshot.stamp.value(),
                keys::all().len()
            ),
            true,
        ));
    if let Some(error) = &snapshot.error {
        panel = panel.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme::ALERT))
                .child(SharedString::from(format!("Settings error: {error}"))),
        );
    }
    // Every key of the table, grouped by area: bool keys are switches,
    // string/number keys are text fields committed with Enter (or Save).
    let mut list = div().flex().flex_col().gap(px(4.0)).relative();
    let mut area = "";
    for key in keys::all() {
        let key_area = crate::settings_ui::area_label(key.name);
        if key_area != area {
            area = key_area;
            list = list.child(
                div()
                    .pt(px(4.0))
                    .text_size(px(9.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::p().text_faint))
                    .child(SharedString::from(area)),
            );
        }
        let value = snapshot.get(key.name);
        let origin = crate::settings_ui::origin_label(snapshot.origin(key.name));
        let editing = ui
            .settings_edit
            .as_ref()
            .filter(|edit| edit.key == key.name && ui.text_focus == TextFocus::SettingsEdit);
        let control: gpui::AnyElement = if key.kind == editroom_settings::Kind::Bool {
            let on = value.as_bool().unwrap_or(false);
            div()
                .id(SharedString::from(format!("setting-toggle-{}", key.name)))
                .h(px(22.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .bg(rgb(if on {
                    theme::p().accent
                } else {
                    theme::p().button
                }))
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::p().text))
                .flex()
                .items_center()
                .child(SharedString::from(if on { "ON" } else { "OFF" }))
                .on_click(action_listener(cx, UiAction::SettingToggle(key.name)))
                .into_any_element()
        } else if key.name == editroom_settings::keys::app::THEME {
            // The Appearance picker: a `‹ value ›` stepper over the five theme
            // choices, writing through the same `Settings::set` path. The
            // resolved look sits next to the value (`system` follows the OS
            // appearance), so the effect is visible right in the panel.
            let value_text = crate::settings_ui::value_text(&value);
            let resolved = crate::theme::resolved().as_str();
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .id("setting-theme-prev")
                        .h(px(22.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme::p().button))
                        .text_size(px(10.5))
                        .text_color(rgb(theme::p().text))
                        .flex()
                        .items_center()
                        .child("‹")
                        .on_click(action_listener(cx, UiAction::SettingCycle(key.name, -1))),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("setting-field-{}", key.name)))
                        .h(px(22.0))
                        .w(px(170.0))
                        .px(px(7.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme::p().field))
                        .border_1()
                        .border_color(theme::ink(theme::p().stroke_alpha))
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(rgb(theme::p().text))
                        .truncate()
                        .child(SharedString::from(format!("{value_text} ({resolved})"))),
                )
                .child(
                    div()
                        .id("setting-theme-next")
                        .h(px(22.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme::p().button))
                        .text_size(px(10.5))
                        .text_color(rgb(theme::p().text))
                        .flex()
                        .items_center()
                        .child("›")
                        .on_click(action_listener(cx, UiAction::SettingCycle(key.name, 1))),
                )
                .into_any_element()
        } else {
            let shown = match editing {
                Some(edit) => format!("{}|", edit.text),
                None => {
                    let text = crate::settings_ui::value_text(&value);
                    if text.is_empty() {
                        "(empty — click to edit)".to_string()
                    } else {
                        text
                    }
                }
            };
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .id(SharedString::from(format!("setting-field-{}", key.name)))
                        .h(px(22.0))
                        .w(px(220.0))
                        .px(px(7.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme::p().field))
                        .border_1()
                        .border_color(if editing.is_some() {
                            rgb(theme::p().accent)
                        } else {
                            theme::ink(theme::p().stroke_alpha)
                        })
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(rgb(theme::p().text))
                        .truncate()
                        .child(SharedString::from(shown))
                        .on_click(action_listener(cx, UiAction::SettingFocus(key.name))),
                )
                .when(editing.is_some(), |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("setting-save-{}", key.name)))
                            .h(px(22.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .bg(rgb(theme::p().button))
                            .text_size(px(10.0))
                            .text_color(rgb(theme::p().text))
                            .flex()
                            .items_center()
                            .child("Save")
                            .on_click(action_listener(cx, UiAction::SettingCommit)),
                    )
                })
                .into_any_element()
        };
        list = list.child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(170.0))
                                .text_size(px(10.5))
                                .text_color(rgb(theme::p().text))
                                .truncate()
                                .child(SharedString::from(key.name)),
                        )
                        .child(control)
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(theme::p().text_faint))
                                .child(SharedString::from(format!("[{origin}]"))),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .id(SharedString::from(format!("setting-reset-{}", key.name)))
                                .h(px(20.0))
                                .px(px(6.0))
                                .rounded(px(5.0))
                                .bg(rgb(theme::p().button))
                                .text_size(px(9.0))
                                .text_color(rgb(theme::p().text_dim))
                                .flex()
                                .items_center()
                                .child("Reset")
                                .on_click(action_listener(cx, UiAction::SettingReset(key.name))),
                        ),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(rgb(theme::p().text_faint))
                        .truncate()
                        .child(SharedString::from(key.doc)),
                ),
        );
    }
    list = list.child(label(
        "CREDENTIALS (environment variables — only checked for presence; never shown or stored)",
    ));
    for (name, set) in crate::settings_ui::credential_status() {
        list = list.child(text_line(
            &format!(
                "{name}: {}",
                if set {
                    "provided via environment variable (value hidden)"
                } else {
                    "not set in the environment"
                }
            ),
            true,
        ));
    }
    list = list
        .child(label("PRIVACY"))
        .child(text_line(
            "Every switch above is read from the settings file on each use (hot reload): editing the file outside the app takes effect without a restart. Credentials (API keys) stay in environment variables and are never written here or printed. No telemetry.",
            true,
        ))
        .child(settings_metric_canvas(ui.settings_metrics.clone(), 1));
    let scroller = div()
        .id("settings-scroll")
        .flex_1()
        .min_h_0()
        .relative()
        .overflow_hidden()
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _w, cx| {
            this.on_settings_scroll(event, cx);
        }))
        .child(settings_metric_canvas(ui.settings_metrics.clone(), 0))
        .child(list.mt(px(-ui.settings_scroll)));
    panel.child(scroller)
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

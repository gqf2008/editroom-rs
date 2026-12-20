//! The side panels added in Wave 2: content Search / Transcript, Magic,
//! Settings and the MCP status/hint. One floating card over the workspace,
//! closed by the same title-bar button (or its Close button).

use gpui::{Context, SharedString, div, prelude::*, px};

use crate::content::{UiAction, Workspace, action_listener};
use crate::i18n::{self, Key};
use crate::state::{Panel, TextFocus, UiState};
use crate::theme;
use crate::view_model::WorkspaceView;

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

pub fn panel_overlay(view: &WorkspaceView, ui: &UiState, cx: &mut Context<Workspace>) -> gpui::Div {
    let title = match ui.panel {
        Panel::Search => i18n::t(Key::SearchTitle),
        Panel::Magic => i18n::t(Key::TitleMagic),
        Panel::Settings => i18n::t(Key::TitleSettings),
        Panel::Mcp => i18n::t(Key::TitleMcpServer),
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
                                .child(i18n::t(Key::CommonClose))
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
    list = list.child(label(i18n::t(Key::SearchQueryLabel)));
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
                i18n::t(Key::SearchPlaceholder).to_string()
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
            .child(SharedString::from(crate::tf!(
                i18n::t(Key::SearchStatus),
                if s.degraded {
                    i18n::t(Key::SearchModeDegraded)
                } else {
                    i18n::t(Key::SearchModeFull)
                },
                if s.searched_tags {
                    i18n::t(Key::SearchBoolYes)
                } else {
                    i18n::t(Key::SearchBoolNo)
                },
                if s.searched_transcript {
                    i18n::t(Key::SearchBoolYes)
                } else {
                    i18n::t(Key::SearchBoolNo)
                },
                s.reason.clone().unwrap_or_default()
            ))),
    );
    list = list.child(text_line(
        &crate::tf!(i18n::t(Key::SearchTranscription), s.transcript_status),
        true,
    ));
    list = list.child(text_line(
        &crate::tf!(i18n::t(Key::SearchTagging), s.tagger_status),
        true,
    ));
    if s.total > 0 {
        let progress = if s.analyzing {
            crate::tf!(
                i18n::t_plural(Key::SearchRunningOne, Key::SearchRunningOther, s.total),
                s.analyzed,
                s.total
            )
        } else {
            crate::tf!(
                i18n::t_plural(Key::SearchCompleteOne, Key::SearchCompleteOther, s.total),
                s.analyzed,
                s.total
            )
        };
        list = list.child(text_line(&progress, true));
    }
    for note in &s.notes {
        list = list.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::ALERT))
                .child(SharedString::from(crate::tf!(
                    i18n::t(Key::SearchNote),
                    note
                ))),
        );
    }
    if s.query.is_empty() {
        list = list.child(text_line(i18n::t(Key::SearchExplainer), true));
    } else if s.hits.is_empty() {
        list = list.child(text_line(i18n::t(Key::SearchNoMatches), true));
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
                        .child(SharedString::from(crate::tf!(
                            i18n::t(Key::SearchSources),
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

fn magic_panel(
    view: &WorkspaceView,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let m = &view.magic;
    let prompt_text = if ui.text_focus == TextFocus::MagicPrompt {
        format!("{}|", ui.magic_prompt)
    } else if ui.magic_prompt.is_empty() {
        i18n::t(Key::MagicPromptPlaceholder).to_string()
    } else {
        ui.magic_prompt.clone()
    };
    let mut panel = div()
        .id("magic-panel-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(label(i18n::t(Key::MagicPromptLabel)))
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
                .child(button(
                    i18n::t(Key::CommonPlan),
                    "magic-plan",
                    UiAction::MagicPlan,
                    cx,
                ))
                .when(m.can_apply, |row| {
                    row.child(button(
                        i18n::t(Key::MagicConfirmApply),
                        "magic-apply",
                        UiAction::MagicApply,
                        cx,
                    ))
                })
                .child(button(
                    i18n::t(Key::CommonCancel),
                    "magic-cancel",
                    UiAction::MagicCancel,
                    cx,
                ))
                .child(text_line(
                    &crate::tf!(
                        i18n::t(Key::MagicProvider),
                        if m.provider.is_empty() {
                            i18n::t(Key::MagicLocalDefault)
                        } else {
                            &m.provider
                        }
                    ),
                    true,
                )),
        )
        .child(label(i18n::t(Key::MagicProvidersLabel)));
    let _ = ui;
    {
        use editroom_settings::{Settings, keys};
        let snap = Settings::current().snapshot();
        let base = snap.string(keys::magic::BASE_URL);
        let model = snap.string(keys::magic::MODEL);
        panel = panel.child(text_line(
            &crate::tf!(
                i18n::t(Key::MagicSettingsLine),
                snap.bool(keys::magic::REMOTE_ENABLED),
                snap.bool(keys::magic::ALLOW_INSECURE_HTTP),
            ),
            true,
        ));
        panel = panel.child(text_line(
            &crate::tf!(
                i18n::t(Key::MagicBaseModelLine),
                if base.is_empty() {
                    i18n::t(Key::MagicOfficialDefaults)
                } else {
                    base.as_str()
                },
                if model.is_empty() {
                    i18n::t(Key::MagicProviderDefault)
                } else {
                    model.as_str()
                },
            ),
            true,
        ));
    }
    for (index, provider) in m.providers.iter().enumerate() {
        let mut header = crate::tf!(
            i18n::t(Key::MagicProviderHeader),
            if provider.available { "●" } else { "○" },
            provider.name,
            if provider.remote {
                i18n::t(Key::MagicRemote)
            } else {
                i18n::t(Key::MagicLocalRules)
            },
            if provider.available {
                i18n::t(Key::MagicReady)
            } else {
                i18n::t(Key::MagicOff)
            },
        );
        if provider.requires_key {
            header.push_str(i18n::t(Key::MagicKeyEnvOnly));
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
                        .child(i18n::t(Key::CommonCheck))
                        .on_click(action_listener(
                            cx,
                            UiAction::MagicCheckProvider(provider.name.clone()),
                        )),
                ),
            );
        panel = panel.child(row);
    }
    if let Some(name) = &m.provider_checking {
        panel = panel.child(text_line(
            &crate::tf!(i18n::t(Key::MagicChecking), name),
            true,
        ));
    }
    if let Some((name, ok, message)) = &m.provider_check {
        panel = panel.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(if *ok { theme::p().text } else { theme::ALERT }))
                .child(SharedString::from(crate::tf!(
                    i18n::t(Key::MagicCheckResult),
                    name,
                    if *ok {
                        i18n::t(Key::MagicOk)
                    } else {
                        i18n::t(Key::MagicError)
                    },
                    message
                ))),
        );
    }
    panel = panel.child(text_line(i18n::t(Key::MagicPrivacy), true));
    if m.planned && !m.lines.is_empty() {
        panel = panel.child(label(i18n::t(Key::MagicPreviewLabel)));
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
        panel = panel.child(label(i18n::t(Key::MagicRecentPrompts)));
        for line in &m.history {
            panel = panel.child(text_line(
                &crate::tf!(i18n::t(Key::MagicHistoryLine), line),
                true,
            ));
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
        .child(label(i18n::t(Key::SettingsFileLabel)))
        .child(text_line(
            &crate::tf!(i18n::t(Key::SettingsFileLine), snapshot.path.display()),
            true,
        ))
        .child(text_line(
            &crate::tf!(
                i18n::t(Key::SettingsStatusLine),
                crate::settings_ui::status_label(snapshot.status),
                snapshot.stamp.value(),
                keys::all().len(),
                i18n::t_plural(
                    Key::SettingsKeyWordOne,
                    Key::SettingsKeyWordOther,
                    keys::all().len()
                )
            ),
            true,
        ));
    if let Some(error) = &snapshot.error {
        panel = panel.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme::ALERT))
                .child(SharedString::from(crate::tf!(
                    i18n::t(Key::SettingsError),
                    error
                ))),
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
                .child(SharedString::from(if on {
                    i18n::t(Key::CommonOn)
                } else {
                    i18n::t(Key::CommonOff)
                }))
                .on_click(action_listener(cx, UiAction::SettingToggle(key.name)))
                .into_any_element()
        } else if key.name == editroom_settings::keys::app::THEME
            || key.name == editroom_settings::keys::app::LANGUAGE
            || key.name == editroom_settings::keys::app::MEDIA_LAYOUT
        {
            // The Appearance / Language pickers: a `‹ value ›` stepper over
            // the choices, writing through the same `Settings::set` path.
            // The resolved value sits next to the choice (`app.theme`'s
            // `system` follows the OS appearance; `app.language`'s `system`
            // follows the OS language and shows that language's own name).
            let is_language = key.name == editroom_settings::keys::app::LANGUAGE;
            let is_media_layout = key.name == editroom_settings::keys::app::MEDIA_LAYOUT;
            let value_text = crate::settings_ui::value_text(&value);
            let resolved: String = if is_language {
                let lang = i18n::Lang::resolve(&value_text, &i18n::system_locales());
                lang.native_name().to_string()
            } else if is_media_layout {
                i18n::t(match crate::state::MediaLibraryLayout::parse(&value_text) {
                    crate::state::MediaLibraryLayout::Thumbnails => Key::LibraryLayoutThumbnails,
                    crate::state::MediaLibraryLayout::List => Key::LibraryLayoutList,
                })
                .to_string()
            } else {
                crate::theme::resolved().as_str().to_string()
            };
            let (prev_id, next_id) = if is_language {
                ("setting-language-prev", "setting-language-next")
            } else if is_media_layout {
                ("setting-media-layout-prev", "setting-media-layout-next")
            } else {
                ("setting-theme-prev", "setting-theme-next")
            };
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .id(prev_id)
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
                        .id(next_id)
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
                        i18n::t(Key::SettingsEmptyField).to_string()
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
                            .child(i18n::t(Key::CommonSave))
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
                                .child(i18n::t(Key::CommonReset))
                                .on_click(action_listener(cx, UiAction::SettingReset(key.name))),
                        ),
                )
                .child(
                    // The localized key description wraps instead of a
                    // single-line truncate: Chinese/Japanese sentences would
                    // otherwise be cut off at the card width.
                    div()
                        .text_size(px(9.0))
                        .text_color(rgb(theme::p().text_faint))
                        .child(SharedString::from(
                            crate::i18n::settings_doc_key(key.name)
                                .map(i18n::t)
                                .unwrap_or(key.doc)
                                .to_string(),
                        )),
                ),
        );
    }
    list = list.child(label(i18n::t(Key::SettingsCredentialsLabel)));
    for (name, set) in crate::settings_ui::credential_status() {
        list = list.child(text_line(
            &format!(
                "{name}: {}",
                if set {
                    i18n::t(Key::SettingsCredProvided)
                } else {
                    i18n::t(Key::SettingsCredNotSet)
                }
            ),
            true,
        ));
    }
    list = list
        .child(label(i18n::t(Key::SettingsPrivacyLabel)))
        .child(text_line(i18n::t(Key::SettingsPrivacyText), true))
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
        .child(label(i18n::t(Key::McpStartLabel)))
        .child(text_line(
            "editroom-mcp --http new          # HTTP Streamable MCP on 127.0.0.1:47920 (POST /mcp)",
            false,
        ))
        .child(text_line("editroom-mcp --http <project.room>", false))
        .child(text_line(
            "editroom-mcp --stdio             # newline-delimited JSON-RPC 2.0 on stdin/stdout",
            false,
        ))
        .child(text_line(i18n::t(Key::McpEndpoint), true))
        .child(button(
            i18n::t(Key::CommonClose),
            "mcp-close",
            UiAction::TogglePanel(Panel::Mcp),
            cx,
        ))
}

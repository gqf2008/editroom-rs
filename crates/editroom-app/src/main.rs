//! Desktop shell for editroom-rs.
//!
//! Two runs share this binary:
//!
//! - the window (`editroom-app`, `--capture …`, `--open …`, `--new`, …):
//!   the real editor (`backend::editor` over `editroom_editor::Editor` +
//!   `Playback`; an empty project with no flags), or — only with an explicit
//!   `--demo` — the aligned demo shell (`backend::real`);
//! - headless `--export <out.mp4>`: the scripted CLI chain over `Editor`
//!   with no window and no event loop (`cli::run_headless`).

#![forbid(unsafe_code)]
// The E2E state snapshot builds one nested serde_json::json! literal per
// session (settings, inspector, magic, library, tabs); the default macro
// recursion limit is too shallow for the expanded JSON tree.
#![recursion_limit = "256"]

mod actions;
mod app_icon;
mod backend;
// Argument parsing stays in every build; the offscreen render itself is
// evidence-only (`Window::render_to_image` is behind GPUI's test support).
#[cfg_attr(not(feature = "evidence"), allow(dead_code))]
mod capture;
mod cli;
mod confirm;
mod content;
mod context_menu;
mod folder_cache;
mod i18n;
mod icons;
mod inspector;
mod library;
mod panels;
mod preview;
mod script;
mod settings_ui;
mod state;
mod text_input;
mod theme;
mod timeline;
mod tooltip;
mod view_model;
mod widgets;

use gpui::{
    App, AppContext as _, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds,
    WindowOptions, actions, point, px, size,
};
use gpui_platform::application;

use editroom_editor::CommandContext;
use editroom_editor::commands::{MenuLocation, commands};

use crate::content::CommandAction;
use crate::i18n::{Key, Lang};

actions!(editroom, [Quit]);

/// The 150 ms menu/command poll checks `app.language` and the OS preferred
/// locales every this many ticks (20 x 150 ms = 3 s).
const LANGUAGE_POLL_TICKS: u32 = 20;

/// One command row of the menu state: its stable id, whether it is enabled
/// and (for `captions`) whether it is in the Remove state.
#[derive(Clone, PartialEq, Debug)]
struct MenuCommand {
    id: &'static str,
    enabled: bool,
    removing_captions: bool,
}

/// The menu bar state: the language the titles are rendered in plus the
/// command rows. Including the language makes a language switch rebuild the
/// menu bar on the next 150 ms poll (the enabled flags may not change).
#[derive(Clone, PartialEq, Debug)]
struct CommandStates {
    lang: Lang,
    items: Vec<MenuCommand>,
}

fn command_states(handle: &backend::BackendHandle) -> CommandStates {
    let lang = i18n::current();
    let items = handle.with(|backend| {
        let context: CommandContext = backend.command_context();
        let removing = backend.captions_removing(&context);
        commands()
            .iter()
            .map(|spec| MenuCommand {
                id: spec.id.0,
                enabled: backend.command_enabled(spec.id.0, &context),
                removing_captions: spec.id.0 == "captions" && removing,
            })
            .collect()
    });
    CommandStates { lang, items }
}

/// The menu bar from the shared command table: File, Edit, Clip, Marker and
/// View (the View menu also carries the Timeline toggles, as the original
/// shows them twice). Names and command titles come from the app's i18n
/// table (the editor crate's English `CommandSpec::title` is never shown);
/// the dynamic Add/Remove Captions title comes from the structured state.
fn build_menus(states: &CommandStates) -> Vec<Menu> {
    let lang = states.lang;
    let mut menus = vec![Menu {
        name: i18n::tr(lang, Key::MenuApp).into(),
        items: vec![MenuItem::action(i18n::tr(lang, Key::TitleQuit), Quit)],
        disabled: false,
    }];
    let sections = [
        (MenuLocation::File, Key::MenuFile),
        (MenuLocation::Edit, Key::MenuEdit),
        (MenuLocation::Clip, Key::MenuClip),
        (MenuLocation::Marker, Key::MenuMarker),
        (MenuLocation::View, Key::MenuView),
    ];
    for (location, name_key) in sections {
        let items: Vec<MenuItem> = commands()
            .iter()
            .filter(|spec| {
                spec.menu == location
                    || (location == MenuLocation::View && spec.menu == MenuLocation::Timeline)
            })
            .map(|spec| {
                let (enabled, title) = states
                    .items
                    .iter()
                    .find(|row| row.id == spec.id.0)
                    .map(|row| {
                        (
                            row.enabled,
                            i18n::command_title(lang, spec.id.0, row.removing_captions),
                        )
                    })
                    .unwrap_or_else(|| (true, i18n::command_title(lang, spec.id.0, false)));
                MenuItem::action(title, CommandAction { id: spec.id.0 }).disabled(!enabled)
            })
            .collect();
        if items.is_empty() {
            continue;
        }
        menus.push(Menu {
            name: i18n::tr(lang, name_key).into(),
            items,
            disabled: false,
        });
    }
    menus
}

fn shutdown_backend(cx: &mut App) {
    if let Some(shell) = cx.try_global::<content::ShellGlobal>() {
        shell.backend.shutdown();
        // Every tab's backend (refreshed each render), not only the handle
        // captured at startup: a window close must stop inactive tabs'
        // workers too.
        for handle in shell.all_backends.borrow().iter() {
            handle.shutdown();
        }
    }
}

/// Prints the `--stats` line when asked and shuts the backend's workers down
/// (the `on_app_quit` observer also shuts the backend down; idempotent).
fn print_stats_and_shutdown(cx: &mut App) {
    if let Some(shell) = cx.try_global::<content::ShellGlobal>()
        && shell.print_stats
    {
        shell.backend.with(|backend| {
            let view = backend.snapshot();
            if let Some(s) = view.player_stats {
                eprintln!(
                    "editroom-app: stats frames_shown={} frames_late={} audio_underruns={} lateness_p50={:.1}ms p95={:.1}ms",
                    s.frames_shown, s.frames_late, s.audio_underruns, s.lateness_p50_ms, s.lateness_p95_ms
                );
            } else {
                eprintln!("editroom-app: stats: no player open");
            }
        });
    }
    shutdown_backend(cx);
}

/// Leaves the application: prints the `--stats` line when asked, shuts the
/// backend's workers down and quits through the platform's standard routine
/// (the `on_app_quit` observer also shuts the backend down; idempotent).
/// Called from the Workspace once the unsaved-changes flow allowed the exit
/// (Quit menu / ⌘Q / Discard / red button).
pub(crate) fn quit_app(cx: &mut App) {
    print_stats_and_shutdown(cx);
    // This exit was already approved by the unsaved flow: the
    // `applicationShouldTerminate:` hook (issue 26) must let AppKit
    // terminate now instead of asking a second time.
    editroom_platform::allow_next_macos_termination();
    cx.quit();
}

/// Answers a deferred external termination (`NSTerminateLater`, issue 26)
/// with YES after the unsaved flow approved the quit: prints `--stats` when
/// asked, shuts the backend down and reports the exit to AppKit. Does not
/// call `cx.quit()` — AppKit is already in its termination sequence.
pub(crate) fn quit_after_external_termination(cx: &mut App) {
    print_stats_and_shutdown(cx);
    // Reply on a later foreground tick, after this GPUI update returned:
    // `replyToApplicationShouldTerminate:YES` lets AppKit run
    // `applicationWillTerminate:` inside the call, and GPUI's quit handler
    // must not be re-entered while the App is borrowed.
    cx.spawn(async move |_| {
        if !editroom_platform::reply_macos_termination(true) {
            eprintln!("editroom-app: external termination reply ignored: no pending request");
        }
    })
    .detach();
}

/// Decides an external termination request (Dock Quit, logout/shutdown,
/// another process's `NSRunningApplication.terminate()`, `NSApp terminate:`)
/// for AppKit's `applicationShouldTerminate:` (issue 26): clean → `Allow`
/// (terminate at once); dirty → `Defer` after raising the same unsaved panel
/// as ⌘Q — the Workspace remembers the deferred reply and answers AppKit
/// when the panel resolves.
#[cfg(target_os = "macos")]
fn request_external_termination(cx: &mut App) -> editroom_platform::TerminationDecision {
    use editroom_platform::TerminationDecision;
    let workspaces: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|handle| handle.downcast::<content::Workspace>())
        .collect();
    // Only the first dirty workspace raises the panel and returns Defer:
    // editroom-rs opens a single Workspace window today, so the loop below
    // is effectively one iteration. With several workspaces a Defer on the
    // first would still answer the one AppKit request, and the other
    // workspaces' dirty tabs would be asked after its Save/Discard plan
    // finishes (or by the safety net if that flow is dropped).
    for handle in workspaces {
        if let Ok(true) = handle.update(cx, |workspace, _window, cx| {
            workspace.begin_external_termination(cx)
        }) {
            return TerminationDecision::Defer;
        }
    }
    // Clean external quit: AppKit terminates as soon as this returns
    // NSTerminateNow. GPUI's applicationWillTerminate only runs
    // `on_app_quit` (shutdown_backend), so print `--stats` and stop the
    // workers here to match `quit_app`; the observer's second
    // `shutdown_backend` is idempotent and the stats line prints once.
    print_stats_and_shutdown(cx);
    TerminationDecision::Allow
}

/// Installs the macOS `applicationShouldTerminate:` hook on GPUI's app
/// delegate class (GPUI 0.3.0 does not implement the method, so external
/// terminations bypass the unsaved panel without it). A failure is logged and
/// never blocks startup.
#[cfg(target_os = "macos")]
fn install_external_termination_hook(cx: &mut App) {
    let async_app = cx.to_async();
    let hook = editroom_platform::install_macos_termination_hook(Box::new(move || {
        async_app.update(request_external_termination)
    }));
    match hook {
        editroom_platform::TerminationHook::Installed => {
            eprintln!(
                "editroom-app: macOS external termination hook installed (applicationShouldTerminate:)"
            );
        }
        editroom_platform::TerminationHook::AlreadyInstalled => {}
        editroom_platform::TerminationHook::UpstreamPresent => eprintln!(
            "editroom-app: app delegate already implements applicationShouldTerminate:; external termination hook left out"
        ),
        editroom_platform::TerminationHook::Unavailable => eprintln!(
            "editroom-app: warning: external termination hook not installed; \
             external quit requests may bypass the unsaved panel"
        ),
    }
}

fn main() {
    let args = match capture::parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("editroom-app: {error}");
            std::process::exit(2);
        }
    };

    // `--export` runs without a window or an event loop.
    if args.is_headless() {
        std::process::exit(cli::run_headless(&args));
    }

    // Refuse a capture this build cannot make before constructing a backend
    // or starting playback (a product build has no offscreen renderer).
    #[cfg(not(feature = "evidence"))]
    if args.capture.is_some() || args.script.is_some() {
        eprintln!(
            "editroom-app: --capture/--script need a build with `--features evidence` \
             (cargo build -p editroom-app --features evidence)"
        );
        std::process::exit(1);
    }

    // Default: the real editor (an empty project unless project flags name
    // one). The aligned demo shell is explicit-only (`--demo`).
    let backend: Box<dyn backend::Backend> = match args.backend_choice() {
        capture::BackendChoice::Demo => Box::new(backend::RealBackend::new()),
        capture::BackendChoice::Editor => match cli::build_editor(&args) {
            Ok(editor) => Box::new(backend::EditorBackend::new(editor)),
            Err(error) => {
                eprintln!("editroom-app: {error}");
                std::process::exit(1);
            }
        },
    };

    application().run(move |cx: &mut App| {
        // ⌘Q is bound to the same `Quit` action as the menu item; the
        // Workspace's action listener (registered on its root view) routes it
        // through the unsaved-changes flow instead of quitting blindly.
        #[cfg(target_os = "macos")]
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);

        let (width, height) = args
            .size
            .unwrap_or((theme::WINDOW_WIDTH, theme::WINDOW_HEIGHT));
        let mut ui = state::UiState::new();
        ui.initial_time = args.at;
        ui.export_vertical = args.export_vertical;
        ui.export_reframe = args.export_reframe;
        ui.script_mode = args.script.is_some();
        if let Some(seconds) = args.zoom {
            ui.initial_zoom = Some(seconds.max(0.5));
            ui.zoom_seconds = Some(seconds.max(0.5));
        }
        let mut backend = backend;
        if let Some(t) = ui.initial_time {
            backend.seek(t);
        }
        if args.play {
            backend.start_playback();
        }
        // Keep the quit observers alive: dropping a Subscription unregisters
        // the observer, so they are stored in the shell global for the life
        // of the app.
        let handle = backend::BackendHandle::new(backend);
        let quit_observer = cx.on_app_quit(move |cx: &mut App| {
            shutdown_backend(cx);
            async {}
        });
        let close_observer = cx.on_window_closed(move |cx, _| {
            // The last window closed (red button or an approved close after
            // saving): leave through the same path as Quit — prints `--stats`
            // once, shuts every tab's backend down and quits the app instead
            // of lingering window-less on macOS (GPUI's default there is
            // `QuitMode::Explicit`).
            if cx.windows().is_empty() {
                quit_app(cx);
            } else {
                shutdown_backend(cx);
            }
        });
        cx.set_global(content::ShellGlobal {
            backend: handle.clone(),
            all_backends: std::cell::RefCell::new(vec![handle.clone()]),
            print_stats: args.stats,
            _observers: std::cell::RefCell::new(vec![quit_observer, close_observer]),
        });
        // `Quit` (menu item / ⌘Q) is handled by the focused Workspace's root
        // view, which has its Window. When no window is active — minimized,
        // hidden or not the main window — GPUI's `dispatch_action` falls back
        // to global listeners only, so drive the Workspace flow from here
        // (clean → quit now; dirty → raise the unsaved panel). Never depends
        // on a render frame.
        cx.on_action(|_: &Quit, cx: &mut App| {
            let active_is_workspace = cx
                .active_window()
                .is_some_and(|handle| handle.downcast::<content::Workspace>().is_some());
            if active_is_workspace {
                return;
            }
            if let Some(handle) = cx
                .windows()
                .into_iter()
                .find_map(|handle| handle.downcast::<content::Workspace>())
            {
                let _ = handle.update(cx, |workspace, window, cx| {
                    workspace.quit_from_menu(window, cx);
                });
            }
        });
        // The initial language comes from the settings file (`app.language`,
        // `system` following the OS preferred languages) before the first
        // menu bar is built; every render re-syncs it.
        i18n::init_from_settings();
        cx.set_menus(build_menus(&command_states(&handle)));
        // External termination requests (Dock Quit, logout/shutdown, another
        // process's NSRunningApplication.terminate(), NSApp terminate:) go
        // through the same unsaved-changes panel as ⌘Q / the red button
        // (issue 26).
        #[cfg(target_os = "macos")]
        install_external_termination_hook(cx);
        // Keep the menu bar's dynamic titles (Add/Remove Captions) and
        // CommandSpec::enabled disabled flags in sync with the session.
        //
        // The same poll follows `app.language = system` while the app runs:
        // every LANGUAGE_POLL_TICKS x 150 ms (3 s) it re-resolves the
        // settings choice against the OS preferred locales
        // (`i18n::follow_language` + `resolve_system_lang_from`). Only a
        // change switches the process language and asks every window to
        // redraw; the menu bar then rebuilds on the next tick because
        // `CommandStates` carries the language.
        {
            let menu_handle = handle.clone();
            cx.spawn(async move |cx| {
                let mut last: Option<CommandStates> = None;
                let mut ticks: u32 = 0;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                    ticks = ticks.wrapping_add(1);
                    if ticks.is_multiple_of(LANGUAGE_POLL_TICKS) {
                        let choice = editroom_settings::Settings::current()
                            .string(editroom_settings::keys::app::LANGUAGE);
                        let locales = i18n::system_locales();
                        if let i18n::LanguageFollow::Switch(lang) =
                            i18n::follow_language(&choice, i18n::current(), &locales)
                        {
                            i18n::set_current(lang);
                            cx.update(|cx| cx.refresh_windows());
                        }
                    }
                    let states = command_states(&menu_handle);
                    if last.as_ref() != Some(&states) {
                        let menus = build_menus(&states);
                        last = Some(states);
                        cx.update(|cx| {
                            cx.set_menus(menus);
                        });
                    }
                }
            })
            .detach();
        }
        // The Dock icon for a bare binary (the `.app` bundle uses AppIcon.icns).
        // Set before activating so the Dock does not flash the generic icon.
        app_icon::install_dock_icon();
        cx.activate(true);

        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(
                    px(theme::WINDOW_MIN_WIDTH),
                    px(theme::WINDOW_MIN_HEIGHT),
                )),
                // X11 window icon (GPUI 0.3.0 reads this field on X11 only).
                icon: app_icon::window_icon(),
                titlebar: Some(TitlebarOptions {
                    title: Some("editroom-rs".into()),
                    // The shell draws the 52pt title bar's background (and
                    // the app name / tabs / pills); the native traffic lights
                    // stay visible on top and are positioned inside the 52pt
                    // bar instead of the default 28pt titlebar. GPUI sizes the
                    // native titlebar container to button_height + 2*y (52pt
                    // for a 16pt button frame at y = 18).
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(16.0), px(18.0))),
                }),
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| content::Workspace::new(handle, ui, cx)),
        );

        #[cfg(feature = "evidence")]
        if let Some(script_path) = args.script.clone() {
            let run = script::runner::ScriptRun {
                opened,
                script_path,
                capture_dir: args.capture_dir.clone(),
                print_stats: args.stats,
            };
            cx.spawn(async move |cx| run.start(cx).await).detach();
            return;
        }
        #[cfg(feature = "evidence")]
        if args.capture.is_some() {
            // Same flow as P0: spawn the capture from the app context; it
            // drives frames by timer, saves the PNG and exits the process.
            let run = capture::CaptureRun { opened, args };
            cx.spawn(async move |cx| run.start(cx).await).detach();
            return;
        }
        // The window is created by the task returned from `open_window`
        // (dropping the task cancels the request): await it so the normal
        // run actually opens its window, and report a failure on stderr.
        // The native title bar and its traffic lights stay visible.
        cx.spawn(async move |_cx| {
            if let Err(error) = opened.await {
                eprintln!("editroom-app: cannot open the window: {error}");
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(lang: Lang, removing_captions: bool) -> CommandStates {
        CommandStates {
            lang,
            items: commands()
                .iter()
                .filter(|spec| spec.id.0 != "captions")
                .map(|spec| MenuCommand {
                    id: spec.id.0,
                    enabled: true,
                    removing_captions: false,
                })
                .chain(std::iter::once(MenuCommand {
                    id: "captions",
                    enabled: true,
                    removing_captions,
                }))
                .collect(),
        }
    }

    #[test]
    fn menus_are_localized_for_every_language() {
        let expected = [
            (Lang::En, "File", "Import Media…", "Add Captions"),
            (Lang::ZhHans, "文件", "导入媒体…", "添加字幕"),
            (Lang::ZhHant, "檔案", "匯入媒體…", "加入字幕"),
            (
                Lang::Ja,
                "ファイル",
                "メディアをインポート…",
                "キャプションを追加",
            ),
        ];
        for (lang, file, import, captions) in expected {
            let menus = build_menus(&states(lang, false));
            // App menu, File, Edit, Clip, Marker, View (some locations may
            // be empty depending on the table).
            let names: Vec<String> = menus.iter().map(|m| m.name.to_string()).collect();
            assert!(names.contains(&file.to_string()), "{lang:?}: {names:?}");
            let file_menu = menus
                .iter()
                .find(|m| m.name.as_ref() == file)
                .expect("file menu");
            let titles: Vec<String> = file_menu
                .items
                .iter()
                .map(|item| match item {
                    MenuItem::Action { name, .. } => name.to_string(),
                    _ => String::new(),
                })
                .collect();
            assert!(titles.contains(&import.to_string()), "{lang:?}: {titles:?}");
            let all_titles: Vec<String> = menus
                .iter()
                .flat_map(|m| m.items.iter())
                .filter_map(|item| match item {
                    MenuItem::Action { name, .. } => Some(name.to_string()),
                    MenuItem::Separator => None,
                    _ => None,
                })
                .collect();
            assert!(
                all_titles.contains(&captions.to_string()),
                "{lang:?}: missing dynamic captions title"
            );
            // The Quit item uses the localized title too.
            let quit = match &menus[0].items[0] {
                MenuItem::Action { name, .. } => name.to_string(),
                _ => String::new(),
            };
            assert_eq!(quit, i18n::tr(lang, Key::TitleQuit));
        }
    }

    #[test]
    fn captions_menu_uses_the_structured_remove_state() {
        let menus = build_menus(&states(Lang::En, true));
        let titles: Vec<String> = menus
            .iter()
            .flat_map(|m| m.items.iter())
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect();
        assert!(titles.contains(&"Remove Captions".to_string()));
        assert!(!titles.contains(&"Add Captions".to_string()));
    }

    #[test]
    fn system_language_follow_switches_and_moves_the_menu_state() {
        let locales =
            |list: &[&str]| -> Vec<String> { list.iter().map(|s| (*s).to_string()).collect() };
        // Unchanged system preference: no switch, no redraw, menu state the
        // same (the poll does nothing).
        assert_eq!(
            i18n::follow_language("system", Lang::En, &locales(&["en-US"])),
            i18n::LanguageFollow::Unchanged
        );
        // System preference becomes Japanese: a switch signal; applying it
        // changes the language `CommandStates` carries, so the menu bar is
        // rebuilt with the Japanese titles (`states` compares unequal).
        let before = states(Lang::En, false);
        let decision = i18n::follow_language("system", Lang::En, &locales(&["ja-JP"]));
        assert_eq!(decision, i18n::LanguageFollow::Switch(Lang::Ja));
        let after = states(Lang::Ja, false);
        assert_ne!(before, after);
        // A fixed setting value is followed too (the file may change while
        // no render runs), and an unchanged one stays quiet.
        assert_eq!(
            i18n::follow_language("zh-Hans", Lang::En, &locales(&["ja-JP"])),
            i18n::LanguageFollow::Switch(Lang::ZhHans)
        );
        assert_eq!(
            i18n::follow_language("ja", Lang::Ja, &locales(&["en-US"])),
            i18n::LanguageFollow::Unchanged
        );
    }

    #[test]
    fn command_states_change_when_the_language_changes() {
        let en = CommandStates {
            lang: Lang::En,
            items: vec![MenuCommand {
                id: "importMedia",
                enabled: true,
                removing_captions: false,
            }],
        };
        let ja = CommandStates {
            lang: Lang::Ja,
            ..en.clone()
        };
        // The poll compares the whole state: a language change (same enabled
        // flags) must still look different so the menu bar is rebuilt.
        assert_ne!(en, ja);
    }
}

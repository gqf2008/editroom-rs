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
mod backend;
// Argument parsing stays in every build; the offscreen render itself is
// evidence-only (`Window::render_to_image` is behind GPUI's test support).
#[cfg_attr(not(feature = "evidence"), allow(dead_code))]
mod capture;
mod cli;
mod confirm;
mod content;
mod icons;
mod inspector;
mod library;
mod panels;
mod preview;
mod script;
mod settings_ui;
mod state;
mod theme;
mod timeline;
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

actions!(editroom, [Quit]);

/// The menu bar from the shared command table: File, Edit, Clip, Marker and
/// View (the View menu also carries the Timeline toggles, as the original
/// shows them twice). Each item dispatches a `CommandAction` to the focused
/// workspace, which runs it through the same table as the keys.
type CommandStates = Vec<(&'static str, String, bool)>;

fn command_states(handle: &backend::BackendHandle) -> CommandStates {
    handle.with(|backend| {
        let context: CommandContext = backend.command_context();
        commands()
            .iter()
            .map(|spec| {
                (
                    spec.id.0,
                    backend.command_title(spec.id.0, &context),
                    backend.command_enabled(spec.id.0, &context),
                )
            })
            .collect()
    })
}

/// The menu bar from the shared command table, with the current dynamic
/// titles (Add/Remove Captions) and `CommandSpec::enabled` → `disabled`.
fn build_menus(states: &CommandStates) -> Vec<Menu> {
    let mut menus = vec![Menu {
        name: "editroom-rs".into(),
        items: vec![MenuItem::action("Quit editroom-rs", Quit)],
        disabled: false,
    }];
    let sections = [
        (MenuLocation::File, "File"),
        (MenuLocation::Edit, "Edit"),
        (MenuLocation::Clip, "Clip"),
        (MenuLocation::Marker, "Marker"),
        (MenuLocation::View, "View"),
    ];
    for (location, name) in sections {
        let items: Vec<MenuItem> = commands()
            .iter()
            .filter(|spec| {
                spec.menu == location
                    || (location == MenuLocation::View && spec.menu == MenuLocation::Timeline)
            })
            .map(|spec| {
                let (title, enabled) = states
                    .iter()
                    .find(|(id, _, _)| *id == spec.id.0)
                    .map(|(_, title, enabled)| (title.clone(), *enabled))
                    .unwrap_or_else(|| (spec.title.to_string(), true));
                MenuItem::action(title, CommandAction { id: spec.id.0 }).disabled(!enabled)
            })
            .collect();
        if items.is_empty() {
            continue;
        }
        menus.push(Menu {
            name: name.into(),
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

/// Leaves the application: prints the `--stats` line when asked, shuts the
/// backend's workers down and quits through the platform's standard routine
/// (the `on_app_quit` observer also shuts the backend down; idempotent).
/// Called from the Workspace once the unsaved-changes flow allowed the exit
/// (Quit menu / ⌘Q / Discard).
pub(crate) fn quit_app(cx: &mut App) {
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
    cx.quit();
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
        cx.set_menus(build_menus(&command_states(&handle)));
        // Keep the menu bar's dynamic titles (Add/Remove Captions) and
        // CommandSpec::enabled disabled flags in sync with the session.
        {
            let menu_handle = handle.clone();
            cx.spawn(async move |cx| {
                let mut last: Option<CommandStates> = None;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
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
        cx.activate(true);

        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(
                    px(theme::WINDOW_MIN_WIDTH),
                    px(theme::WINDOW_MIN_HEIGHT),
                )),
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

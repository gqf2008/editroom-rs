//! Desktop shell for editroom-rs.
//!
//! P1 Stage A: the editor window as the original Editroom looks — media
//! library, viewer with transport, inspector, and the timeline with filmstrip
//! clips, mirrored waveforms and the orange playhead — driven by stub data
//! behind `backend::Backend` until `editroom-project` / `editroom-media` land.

mod backend;
// Argument parsing stays in every build; the offscreen render itself is
// evidence-only (`Window::render_to_image` is behind GPUI's test support).
#[cfg_attr(not(feature = "evidence"), allow(dead_code))]
mod capture;
mod content;
mod icons;
mod inspector;
mod library;
mod preview;
mod state;
mod theme;
mod timeline;
mod view_model;
mod widgets;

use gpui::{
    App, AppContext as _, Bounds, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions,
    actions, px, size,
};
use gpui_platform::application;

actions!(editroom, [Quit]);

fn main() {
    let capture = match capture::parse_args() {
        Ok(capture) => capture,
        Err(error) => {
            eprintln!("editroom-app: {error}");
            std::process::exit(2);
        }
    };

    application().run(move |cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![Menu {
            name: "editroom-rs".into(),
            items: vec![MenuItem::action("Quit editroom-rs", Quit)],
            disabled: false,
        }]);
        cx.activate(true);

        let (width, height) = capture
            .size
            .unwrap_or((theme::WINDOW_WIDTH, theme::WINDOW_HEIGHT));
        let mut ui = state::UiState::new();
        ui.initial_time = capture.at;
        if let Some(seconds) = capture.zoom {
            ui.initial_zoom = Some(seconds.max(0.5));
        }
        let mut backend: Box<dyn backend::Backend> = Box::new(backend::RealBackend::new());
        if let Some(t) = ui.initial_time {
            backend.seek(t);
        }
        if let Some(seconds) = ui.initial_zoom {
            ui.zoom_seconds = Some(seconds);
        }

        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let handle = backend::BackendHandle::new(backend);
        cx.set_global(content::ShellGlobal {
            backend: handle.clone(),
        });
        let workspace = content::Workspace {
            backend: handle,
            ui,
        };
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(
                    px(theme::WINDOW_MIN_WIDTH),
                    px(theme::WINDOW_MIN_HEIGHT),
                )),
                titlebar: Some(TitlebarOptions {
                    title: Some("editroom-rs".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| workspace),
        );

        #[cfg(feature = "evidence")]
        if capture.path.is_some() {
            // Same flow as P0: spawn the capture from the app context; it
            // drives frames by timer, saves the PNG and exits the process.
            let run = capture::CaptureRun {
                opened,
                args: capture,
            };
            cx.spawn(async move |cx| run.start(cx).await).detach();
            return;
        }
        #[cfg(not(feature = "evidence"))]
        if capture.path.is_some() {
            // `render_to_image` is behind GPUI's test-support feature, so a
            // product build cannot capture; say so instead of silently
            // opening a normal window.
            eprintln!(
                "editroom-app: --capture needs a build with `--features evidence` \
                 (cargo build -p editroom-app --features evidence)"
            );
            std::process::exit(1);
        }
        cx.spawn(async move |cx| {
            if let Ok(handle) = opened.await {
                let _ = cx.update_window(handle.into(), |_, window, _| {
                    // The shell draws its own 52pt title bar and traffic
                    // lights; hide the native title bar (and its buttons) so
                    // an unlocked session does not show two sets.
                    #[cfg(target_os = "macos")]
                    window.set_native_titlebar_visibility(false);
                });
            }
        })
        .detach();
    });
}

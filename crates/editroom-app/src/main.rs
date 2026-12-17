//! Desktop shell for editroom-rs.
//!
//! Phase 0 only proves the toolchain end to end: a GPUI window opens on
//! macOS and renders the three regions an editor will eventually fill
//! (viewer, timeline, inspector). No media is decoded here yet.

use editroom_export::exporter_capability;
use editroom_media::engine_capability;
use gpui::{
    App, AppContext as _, Bounds, Context, Menu, MenuItem, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, relative, rgb, size,
};
use gpui_platform::application;

actions!(editroom, [Quit]);

/// `--capture <png>`: write one rendered frame there and exit.
#[cfg(feature = "evidence")]
fn capture_path() -> Option<std::path::PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--capture" {
            return args.next().map(std::path::PathBuf::from);
        }
    }
    None
}

/// Root view of the Phase 0 shell.
struct Shell {
    media: &'static str,
    export: String,
}

impl Shell {
    fn new() -> Self {
        Self {
            media: engine_capability(),
            export: exporter_capability(),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("shell")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1b1d21))
            .text_color(rgb(0xe8e9ec))
            .font_family("System Ui")
            // Toolbar / header strip.
            .child(
                div()
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .px_4()
                    .gap_3()
                    .bg(rgb(0x26292f))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("editroom-rs"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0x3b3f47))
                            .text_xs()
                            .child("Phase 0 · scaffold"),
                    ),
            )
            // Main area: inspector on the right, viewer on the left.
            .child(
                div().flex_1().flex().min_h_0().child(
                    div()
                        .flex_1()
                        .flex()
                        .justify_center()
                        .items_center()
                        .bg(rgb(0x111214))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(320.0))
                                        .h(px(180.0))
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(rgb(0x4a4f58))
                                        .bg(rgb(0x2a66d9)),
                                )
                                .child(div().text_sm().child("Viewer placeholder")),
                        ),
                ),
            )
            // Timeline placeholder: three tracks, one clip each.
            .child(
                div()
                    .h(px(132.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .bg(rgb(0x202329))
                    .child(track("V2", 0.55, rgb(0x8a5cd6)))
                    .child(track("V1", 0.85, rgb(0x3f8f5a)))
                    .child(track("A1", 0.70, rgb(0xd69a3c))),
            )
            // Status bar.
            .child(
                div()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .px_4()
                    .gap_6()
                    .bg(rgb(0x26292f))
                    .text_xs()
                    .text_color(rgb(0xaeb3bc))
                    .child(SharedString::from(format!("media: {}", self.media)))
                    .child(SharedString::from(self.export.clone())),
            )
    }
}

/// One placeholder timeline track: a label plus a colored clip bar.
fn track(label: &'static str, fill: f32, color: gpui::Rgba) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .w(px(28.0))
                .text_xs()
                .text_color(rgb(0xaeb3bc))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .h(px(24.0))
                .rounded_md()
                .bg(rgb(0x2c3037))
                .child(div().h_full().w(relative(fill)).rounded_md().bg(color)),
        )
}

fn main() {
    #[cfg(feature = "evidence")]
    let capture = capture_path();
    application().run(|cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![Menu {
            name: "editroom-rs".into(),
            items: vec![MenuItem::action("Quit editroom-rs", Quit)],
            disabled: false,
        }]);
        cx.activate(true);

        let bounds = Bounds::centered(None, size(px(1120.0), px(760.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("editroom-rs".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Shell::new()),
        );
        #[cfg(feature = "evidence")]
        if let Some(path) = capture {
            capture_frame(opened, path, cx);
            return;
        }
        opened.detach_and_log_err(cx);
    });
}

/// Renders the window a few times offscreen, keeps one frame as PNG and ends
/// the process. The exit code says whether the frame had content: 0 yes, 3
/// blank, 1 no window.
///
/// Used where `screencapture` cannot: it needs an unlocked session and the
/// Screen Recording permission, while this only needs the Metal renderer.
#[cfg(feature = "evidence")]
fn capture_frame(
    opened: gpui::Task<gpui::Result<gpui::WindowHandle<Shell>>>,
    path: std::path::PathBuf,
    cx: &mut App,
) {
    use std::time::Duration;
    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        let handle: gpui::AnyWindowHandle = match opened.await {
            Ok(handle) => handle.into(),
            Err(error) => {
                eprintln!("editroom-app: cannot open the window: {error}");
                std::process::exit(1);
            }
        };
        // The display link does not run for an occluded window (locked
        // session), so the frames are drawn by hand until fonts are ready.
        let mut last = None;
        for _ in 0..5 {
            let frame = cx.update_window(handle, |_, window, cx| {
                let _ = window.draw(cx);
                window.render_to_image().map(|image| {
                    let colors = distinct_colors(&image);
                    (image, colors)
                })
            });
            match frame {
                Ok(Ok(frame)) => last = Some(frame),
                Ok(Err(error)) => eprintln!("editroom-app: render failed: {error:#}"),
                Err(_) => std::process::exit(1),
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        let Some((image, colors)) = last else {
            eprintln!("editroom-app: no frame could be rendered");
            std::process::exit(1);
        };
        let (width, height) = (image.width(), image.height());
        if let Err(error) = image.save(&path) {
            eprintln!("editroom-app: cannot write {}: {error}", path.display());
            std::process::exit(1);
        }
        // Flat backgrounds, borders and text add up to well over this.
        if colors < 12 {
            eprintln!(
                "editroom-app: BLANK frame ({colors} colours) written to {}",
                path.display()
            );
            std::process::exit(3);
        }
        eprintln!(
            "editroom-app: captured {}x{height} px, {colors} colours -> {}",
            width,
            path.display()
        );
        std::process::exit(0);
    })
    .detach();
}

/// Number of different colours in the frame, sampled every third pixel.
#[cfg(feature = "evidence")]
fn distinct_colors(image: &image::RgbaImage) -> usize {
    let mut colors = std::collections::HashSet::new();
    for pixel in image.pixels().step_by(3) {
        colors.insert(pixel.0);
    }
    colors.len()
}

//! `--capture <png> [--size WxH] [--at <sec>] [--empty] [--zoom <sec>]`:
//! open the window, drive frames by timer (no display link on a locked
//! session), render offscreen, write one PNG and judge it non-blank by
//! counting colours. Exit 0 non-blank, 3 blank, 1 no window / no frame.

/// The arguments `--capture` carries, parsed from the CLI.
#[derive(Default)]
pub struct CaptureArgs {
    pub path: Option<std::path::PathBuf>,
    pub size: Option<(f32, f32)>,
    pub at: Option<f64>,
    pub zoom: Option<f64>,
}

/// Parse the CLI: anything after `--capture` belongs to the capture run.
pub fn parse_args() -> CaptureArgs {
    let mut args = CaptureArgs::default();
    let mut argv = std::env::args_os().skip(1);
    let mut after_capture = false;
    while let Some(arg) = argv.next() {
        let arg = arg.to_string_lossy().into_owned();
        if !after_capture {
            if arg == "--capture" {
                after_capture = true;
                args.path = argv.next().map(std::path::PathBuf::from);
            }
            continue;
        }
        match arg.as_str() {
            "--size" => {
                if let Some(spec) = argv.next() {
                    let spec = spec.to_string_lossy().into_owned();
                    if let Some((w, h)) = spec
                        .split_once('x')
                        .and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)))
                    {
                        args.size = Some((w, h));
                    }
                }
            }
            "--at" => {
                args.at = argv
                    .next()
                    .and_then(|v| v.to_string_lossy().parse::<f64>().ok());
            }
            "--zoom" => {
                args.zoom = argv
                    .next()
                    .and_then(|v| v.to_string_lossy().parse::<f64>().ok());
            }
            _ => {}
        }
    }
    args
}

/// The capture handed to the async task: the window task and the parsed CLI.
#[cfg(feature = "evidence")]
pub struct CaptureRun {
    pub opened: gpui::Task<gpui::Result<gpui::WindowHandle<crate::content::Workspace>>>,
    pub args: CaptureArgs,
}

#[cfg(feature = "evidence")]
impl CaptureRun {
    /// Drives the capture: waits for the window, draws a few frames by hand
    /// with timer waits between (fonts and layout need a pass to settle),
    /// then saves the last frame and counts colours. Ends the process.
    pub async fn start(self, cx: &mut gpui::AsyncApp) {
        use gpui::AppContext as _;
        use std::time::Duration;

        let handle: gpui::AnyWindowHandle = match self.opened.await {
            Ok(handle) => handle.into(),
            Err(error) => {
                eprintln!("editroom-app: cannot open the window: {error}");
                std::process::exit(1);
            }
        };
        let args = self.args;

        // The display link does not run for an occluded window (locked
        // session), so frames are drawn by hand. The first decodes take a
        // few seconds (filmstrips and waveforms over the demo files), so the
        // loop polls until the backend reports ready and then a few frames
        // more, for at most ~90s.
        let mut last = None;
        let mut ready_frames = 0;
        let started = std::time::Instant::now();
        loop {
            let frame = cx.update_window(handle, |_workspace, window, cx| {
                let _ = window.draw(cx);
                let ready = cx
                    .try_global::<crate::content::ShellGlobal>()
                    .map(|shell| shell.backend.snapshot().ready)
                    .unwrap_or(false);
                (
                    ready,
                    window.render_to_image().map(|image| {
                        let colors = distinct_colors(&image);
                        (image, colors)
                    }),
                )
            });
            match frame {
                Ok((ready, Ok(frame))) => {
                    last = Some(frame);
                    ready_frames = if ready { ready_frames + 1 } else { 0 };
                }
                Ok((_, Err(error))) => eprintln!("editroom-app: render failed: {error:#}"),
                Err(_) => std::process::exit(1),
            }
            if ready_frames >= 4 || started.elapsed() > Duration::from_secs(90) {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
        }

        let Some((image, colors)) = last else {
            eprintln!("editroom-app: no frame could be rendered");
            std::process::exit(1);
        };
        let Some(path) = args.path else {
            eprintln!("editroom-app: --capture needs a path");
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
            "editroom-app: captured {width}x{height} px, {colors} colours -> {}",
            path.display()
        );
        // Stdout stays clean; the path is the machine-readable output.
        println!("{}", path.display());
        std::process::exit(0);
    }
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

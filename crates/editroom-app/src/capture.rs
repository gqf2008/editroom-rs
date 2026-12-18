//! `--capture <png> [--size WxH] [--at <sec>] [--zoom <sec>]`:
//! open the window, drive frames by timer (no display link on a locked
//! session), render offscreen, write one PNG and judge it non-blank by
//! counting colours. Exit 0 non-blank, 3 blank, 4 decodes timed out, 5 a
//! decode failed, 2 bad arguments, 1 no window / no frame.
//!
//! Only the `evidence` feature build can capture: `Window::render_to_image`
//! lives behind GPUI's test-support feature. A non-evidence build given
//! `--capture` exits with a clear error instead of opening a plain window.

use std::ffi::OsString;
use std::path::PathBuf;

/// The arguments `--capture` carries, parsed from the CLI.
#[derive(Debug, Default, PartialEq)]
pub struct CaptureArgs {
    pub path: Option<PathBuf>,
    pub size: Option<(f32, f32)>,
    pub at: Option<f64>,
    pub zoom: Option<f64>,
}

/// Parse the process arguments.
pub fn parse_args() -> Result<CaptureArgs, String> {
    parse_args_from(std::env::args_os().skip(1))
}

/// Parse an argument list: anything after `--capture <path>` belongs to the
/// capture run. Invalid or missing values for the known flags are errors
/// (they used to be ignored silently, which froze a default size).
pub fn parse_args_from<I>(args: I) -> Result<CaptureArgs, String>
where
    I: IntoIterator<Item = OsString>,
{
    let mut parsed = CaptureArgs::default();
    let mut argv = args.into_iter();
    let mut after_capture = false;
    while let Some(raw) = argv.next() {
        let arg = raw.to_string_lossy().into_owned();
        if !after_capture {
            if arg == "--capture" {
                after_capture = true;
                match argv.next() {
                    Some(path) => parsed.path = Some(PathBuf::from(path)),
                    None => return Err("--capture needs a path".to_string()),
                }
            }
            continue;
        }
        match arg.as_str() {
            "--size" => {
                let value = argv
                    .next()
                    .ok_or_else(|| "--size needs a value like 1714x1021".to_string())?;
                let spec = value.to_string_lossy().into_owned();
                let (w, h) = spec
                    .split_once('x')
                    .ok_or_else(|| format!("--size expects WxH, got {spec:?}"))?;
                let w: f32 = w
                    .parse()
                    .map_err(|_| format!("--size width is not a number: {spec:?}"))?;
                let h: f32 = h
                    .parse()
                    .map_err(|_| format!("--size height is not a number: {spec:?}"))?;
                if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
                    return Err(format!("--size needs positive dimensions, got {spec:?}"));
                }
                parsed.size = Some((w, h));
            }
            "--at" => {
                let value = argv
                    .next()
                    .ok_or_else(|| "--at needs a time in seconds".to_string())?;
                let spec = value.to_string_lossy().into_owned();
                let at: f64 = spec
                    .parse()
                    .map_err(|_| format!("--at is not a number: {spec:?}"))?;
                if !(at.is_finite() && at >= 0.0) {
                    return Err(format!("--at needs a finite, non-negative time: {spec:?}"));
                }
                parsed.at = Some(at);
            }
            "--zoom" => {
                let value = argv
                    .next()
                    .ok_or_else(|| "--zoom needs a number of seconds".to_string())?;
                let spec = value.to_string_lossy().into_owned();
                let zoom: f64 = spec
                    .parse()
                    .map_err(|_| format!("--zoom is not a number: {spec:?}"))?;
                if !(zoom.is_finite() && zoom > 0.0) {
                    return Err(format!("--zoom needs a positive number: {spec:?}"));
                }
                parsed.zoom = Some(zoom);
            }
            _ => {}
        }
    }
    Ok(parsed)
}

/// The capture handed to the async task: the window task and the parsed CLI.
#[cfg(feature = "evidence")]
pub struct CaptureRun {
    pub opened: gpui::Task<gpui::Result<gpui::WindowHandle<crate::content::Workspace>>>,
    pub args: CaptureArgs,
}

/// Stops the backend's decode thread before the process exits. `process::exit`
/// is kept because the capture must hand a meaningful exit code (0/1/3/4/5)
/// back to the scripts, which `cx.quit()` cannot do; the worker is shut down
/// first so it never outlives the process abruptly.
#[cfg(feature = "evidence")]
fn exit_with(cx: &mut gpui::AsyncApp, code: i32) -> ! {
    cx.update(|cx| {
        if let Some(shell) = cx.try_global::<crate::content::ShellGlobal>() {
            shell.backend.shutdown();
        }
    });
    std::process::exit(code);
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
                exit_with(cx, 1);
            }
        };
        let args = self.args;
        // Hide the native title bar/traffic lights right after the window
        // exists (the shell draws its own); the same call the normal run
        // makes once `opened` resolves.
        let _ = cx.update_window(handle, |_, window, _| {
            #[cfg(target_os = "macos")]
            window.set_native_titlebar_visibility(false);
        });

        // The display link does not run for an occluded window (locked
        // session), so frames are drawn by hand. The first decodes take a
        // few seconds (filmstrips and waveforms over the demo files), so the
        // loop polls until the backend reports ready and then a few frames
        // more, for at most ~90s.
        let mut last = None;
        let mut ready_frames = 0;
        let mut timed_out = false;
        let started = std::time::Instant::now();
        loop {
            let frame = cx.update_window(handle, |_workspace, window, cx| {
                let _ = window.draw(cx);
                let (is_ready, failed) = cx
                    .try_global::<crate::content::ShellGlobal>()
                    .map(|shell| {
                        let snapshot = shell.backend.snapshot();
                        (snapshot.ready, snapshot.decode_failures)
                    })
                    .unwrap_or((false, 0));
                (
                    is_ready,
                    failed,
                    window.render_to_image().map(|image| {
                        let colors = distinct_colors(&image);
                        (image, colors)
                    }),
                )
            });
            match frame {
                Ok((is_ready, _failed, rendered)) => match rendered {
                    Ok(frame) => {
                        last = Some(frame);
                        ready_frames = if is_ready { ready_frames + 1 } else { 0 };
                    }
                    Err(error) => eprintln!("editroom-app: render failed: {error:#}"),
                },
                Err(error) => {
                    eprintln!("editroom-app: window closed during capture: {error:#}");
                    exit_with(cx, 1);
                }
            }
            if ready_frames >= 4 {
                break;
            }
            if started.elapsed() > Duration::from_secs(90) {
                timed_out = true;
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
        }

        let (ready, failures) = cx.update(|cx| {
            cx.try_global::<crate::content::ShellGlobal>()
                .map(|shell| {
                    let snapshot = shell.backend.snapshot();
                    (snapshot.ready, snapshot.decode_failures)
                })
                .unwrap_or((false, 0))
        });
        // A timeout or a failed decode must not look like a successful
        // capture to the gates: report it on stderr and exit non-zero.
        if timed_out || !ready {
            eprintln!(
                "editroom-app: capture timed out after {:.0}s waiting for the decodes \
                 (ready={ready}, decode failures={failures})",
                started.elapsed().as_secs_f64()
            );
            exit_with(cx, 4);
        }
        if failures > 0 {
            eprintln!(
                "editroom-app: {failures} decode failure(s) logged above; refusing a successful capture"
            );
            exit_with(cx, 5);
        }

        let Some((image, colors)) = last else {
            eprintln!("editroom-app: no frame could be rendered");
            exit_with(cx, 1);
        };
        let Some(path) = args.path else {
            eprintln!("editroom-app: --capture needs a path");
            exit_with(cx, 1);
        };
        let (width, height) = (image.width(), image.height());
        if let Err(error) = image.save(&path) {
            eprintln!("editroom-app: cannot write {}: {error}", path.display());
            exit_with(cx, 1);
        }
        // Flat backgrounds, borders and text add up to well over this.
        if colors < 12 {
            eprintln!(
                "editroom-app: BLANK frame ({colors} colours) written to {}",
                path.display()
            );
            exit_with(cx, 3);
        }
        eprintln!(
            "editroom-app: captured {width}x{height} px, {colors} colours -> {}",
            path.display()
        );
        // Stdout stays clean: the path is not echoed there (scripts pass it
        // in; stderr carries the diagnostics).
        exit_with(cx, 0);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn parse_args_reads_capture_path_and_options() {
        let parsed = parse_args_from(args(&[
            "--capture",
            "out.png",
            "--size",
            "1714x1021",
            "--at",
            "15.3",
            "--zoom",
            "4",
        ]))
        .unwrap();
        assert_eq!(
            parsed.path.as_deref(),
            Some(std::path::Path::new("out.png"))
        );
        assert_eq!(parsed.size, Some((1714.0, 1021.0)));
        assert_eq!(parsed.at, Some(15.3));
        assert_eq!(parsed.zoom, Some(4.0));
    }

    #[test]
    fn parse_args_without_capture_ignores_everything() {
        let parsed = parse_args_from(args(&["--size", "bad", "--at", "x"])).unwrap();
        assert_eq!(parsed, CaptureArgs::default());
    }

    #[test]
    fn parse_args_rejects_missing_and_invalid_values() {
        // --capture without a path.
        assert!(parse_args_from(args(&["--capture"])).is_err());
        // --size that does not parse used to be dropped silently.
        assert!(parse_args_from(args(&["--capture", "a.png", "--size", "wide"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--size", "0x10"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--size"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--at", "soon"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--at", "-1"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--zoom", "0"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--zoom"])).is_err());
    }
}

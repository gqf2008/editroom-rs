//! Command-line arguments and the offscreen `--capture` run.
//!
//! The CLI serves three runs (all of them parse the same [`Args`]):
//!
//! - the real editor (the default, with `--open`, `--new`, `--import`, … or
//!   no flags at all): `editroom_editor::Editor` behind `backend::editor`,
//!   optionally scripted with `--append`, `--select`, `--split`, `--marker`,
//!   `--trim`, `--save` and `--export`;
//! - the demo shell (`--demo` only): the aligned demo cut behind
//!   `backend::real` (used by `scripts/smoke.sh` and `scripts/ui-align.sh`);
//! - the offscreen evidence run `--capture <png> [--size WxH] [--at <sec>]
//!   [--zoom <sec>] [--play]`: open the window, drive frames by timer (no
//!   display link on a locked session), render offscreen, write one PNG and
//!   judge it non-blank by counting colours. Exit 0 non-blank, 3 blank,
//!   4 decodes timed out, 5 a decode failed, 2 bad arguments, 1 no window /
//!   no frame.
//!
//! `--export <out.mp4>` runs headless (no window, no event loop) and exits 0
//! on success, non-zero on failure; progress goes to stderr. It cannot be
//! combined with `--capture`.
//!
//! Only the `evidence` feature build can capture: `Window::render_to_image`
//! lives behind GPUI's test-support feature. A non-evidence build given
//! `--capture` exits with a clear error instead of opening a plain window.

use std::ffi::OsString;
use std::path::PathBuf;

/// Which edge of a clip `--trim` moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimSide {
    Head,
    Tail,
}

/// One `--trim <clip>:<head|tail>:<to>` argument.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimSpec {
    /// 0-based index into the timeline's clips (in snapshot order).
    pub clip: usize,
    pub edge: TrimSide,
    /// The new edge time on the timeline, in seconds.
    pub to: f64,
}

/// The parsed command line.
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Args {
    pub capture: Option<PathBuf>,
    pub size: Option<(f32, f32)>,
    pub at: Option<f64>,
    pub zoom: Option<f64>,
    /// `--play`: capture while `Playback` is running.
    pub play: bool,
    /// `--demo`: the aligned demo shell instead of the real editor. Cannot
    /// be combined with project or export flags.
    pub demo: bool,
    /// `--open <path>`: `Editor::open` a `.room` / `.cutplay` file.
    pub open: Option<PathBuf>,
    /// `--new`: start from `Editor::empty()`.
    pub new_project: bool,
    /// `--import <media>` (repeatable): `Editor::import`.
    pub imports: Vec<PathBuf>,
    /// `--append`: append the imported items to the timeline (V1 / A1).
    pub append: bool,
    /// `--split <sec>`: split at the playhead.
    pub split: Option<f64>,
    /// `--marker <sec>:<name>` (repeatable).
    pub markers: Vec<(f64, String)>,
    /// `--select <clip index>`.
    pub select: Option<usize>,
    /// `--trim <clip>:<head|tail>:<to>`.
    pub trim: Option<TrimSpec>,
    /// `--save <path>`: `Editor::save`.
    pub save: Option<PathBuf>,
    /// `--export <out.mp4>`: headless export.
    pub export: Option<PathBuf>,
    /// `--overwrite`: allow the export to replace an existing target file.
    pub overwrite: bool,
    /// `--script <file>`: E2E script mode (drives the real Workspace).
    pub script: Option<PathBuf>,
    /// `--capture-dir <dir>`: where script screenshots are written.
    pub capture_dir: Option<PathBuf>,
    /// `--stats`: print Playback::stats() counters to stderr on exit.
    pub stats: bool,
    /// `--export-vertical` (the original's flag, ExportSheet.swift:366): the
    /// export sheet opens on the vertical 9:16 shape with its crop centred at
    /// (0.3, 0.5).
    pub export_vertical: bool,
    /// `--export-reframe X,Y` (extension): the crop centre the export sheet
    /// opens with, 0…1 across and down.
    pub export_reframe: Option<(f64, f64)>,
}

/// Which backend the window runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendChoice {
    /// The real editor session (`EditorBackend` over `Editor::empty()` or a
    /// project from the CLI flags).
    Editor,
    /// The aligned demo shell (`RealBackend`, the reference look). Only with
    /// an explicit `--demo`.
    Demo,
}

impl Args {
    /// The backend the window should create: the real editor unless `--demo`
    /// was passed explicitly.
    pub fn backend_choice(&self) -> BackendChoice {
        if self.demo {
            BackendChoice::Demo
        } else {
            BackendChoice::Editor
        }
    }

    /// Whether any flag names or edits a project (not allowed with --demo).
    fn has_project_flags(&self) -> bool {
        self.open.is_some()
            || self.new_project
            || !self.imports.is_empty()
            || self.append
            || self.split.is_some()
            || !self.markers.is_empty()
            || self.select.is_some()
            || self.trim.is_some()
            || self.save.is_some()
            || self.export.is_some()
            || self.export_vertical
            || self.export_reframe.is_some()
    }

    /// Whether this invocation runs without a window (`--export`).
    pub fn is_headless(&self) -> bool {
        self.export.is_some() && self.capture.is_none()
    }
}

/// Parse the process arguments.
pub fn parse_args() -> Result<Args, String> {
    parse_args_from(std::env::args_os().skip(1))
}

fn next_value(argv: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<OsString, String> {
    argv.next().ok_or_else(|| format!("{flag} needs a value"))
}

fn parse_time(raw: OsString, flag: &str) -> Result<f64, String> {
    let spec = raw.to_string_lossy().into_owned();
    let value: f64 = spec
        .parse()
        .map_err(|_| format!("{flag} is not a number: {spec:?}"))?;
    if !(value.is_finite() && value >= 0.0) {
        return Err(format!(
            "{flag} needs a finite, non-negative time: {spec:?}"
        ));
    }
    Ok(value)
}

/// Parse an argument list. Every argument is a flag; unknown flags and
/// missing or invalid values are errors (they used to be ignored silently,
/// which froze a default size).
pub fn parse_args_from<I>(args: I) -> Result<Args, String>
where
    I: IntoIterator<Item = OsString>,
{
    let mut parsed = Args::default();
    let mut argv = args.into_iter().peekable();
    while let Some(raw) = argv.next() {
        let arg = raw.to_string_lossy().into_owned();
        match arg.as_str() {
            "--capture" => {
                parsed.capture = Some(PathBuf::from(next_value(&mut argv, "--capture")?));
            }
            "--size" => {
                let spec = next_value(&mut argv, "--size")?
                    .to_string_lossy()
                    .into_owned();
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
            "--at" => parsed.at = Some(parse_time(next_value(&mut argv, "--at")?, "--at")?),
            "--zoom" => {
                let spec = next_value(&mut argv, "--zoom")?
                    .to_string_lossy()
                    .into_owned();
                let zoom: f64 = spec
                    .parse()
                    .map_err(|_| format!("--zoom is not a number: {spec:?}"))?;
                if !(zoom.is_finite() && zoom > 0.0) {
                    return Err(format!("--zoom needs a positive number: {spec:?}"));
                }
                parsed.zoom = Some(zoom);
            }
            "--play" => parsed.play = true,
            "--demo" => parsed.demo = true,
            "--new" => parsed.new_project = true,
            "--append" => parsed.append = true,
            "--open" => parsed.open = Some(PathBuf::from(next_value(&mut argv, "--open")?)),
            "--import" => parsed
                .imports
                .push(PathBuf::from(next_value(&mut argv, "--import")?)),
            "--split" => {
                parsed.split = Some(parse_time(next_value(&mut argv, "--split")?, "--split")?);
            }
            "--marker" => {
                let spec = next_value(&mut argv, "--marker")?
                    .to_string_lossy()
                    .into_owned();
                let (time, name) = spec
                    .split_once(':')
                    .ok_or_else(|| format!("--marker expects <sec>:<name>, got {spec:?}"))?;
                let time: f64 = time
                    .parse()
                    .map_err(|_| format!("--marker time is not a number: {spec:?}"))?;
                if !(time.is_finite() && time >= 0.0) {
                    return Err(format!(
                        "--marker needs a finite, non-negative time: {spec:?}"
                    ));
                }
                parsed.markers.push((time, name.to_string()));
            }
            "--select" => {
                let spec = next_value(&mut argv, "--select")?
                    .to_string_lossy()
                    .into_owned();
                let index: usize = spec
                    .parse()
                    .map_err(|_| format!("--select expects a clip index, got {spec:?}"))?;
                parsed.select = Some(index);
            }
            "--trim" => {
                let spec = next_value(&mut argv, "--trim")?
                    .to_string_lossy()
                    .into_owned();
                parsed.trim = Some(parse_trim(&spec)?);
            }
            "--save" => parsed.save = Some(PathBuf::from(next_value(&mut argv, "--save")?)),
            "--export" => {
                parsed.export = Some(PathBuf::from(next_value(&mut argv, "--export")?));
            }
            "--overwrite" => parsed.overwrite = true,
            "--script" => {
                parsed.script = Some(PathBuf::from(next_value(&mut argv, "--script")?));
            }
            "--capture-dir" => {
                parsed.capture_dir = Some(PathBuf::from(next_value(&mut argv, "--capture-dir")?));
            }
            "--stats" => parsed.stats = true,
            "--export-vertical" => parsed.export_vertical = true,
            "--export-reframe" => {
                let spec = next_value(&mut argv, "--export-reframe")?
                    .to_string_lossy()
                    .into_owned();
                parsed.export_reframe = Some(parse_reframe(&spec)?);
            }
            other => return Err(format!("unknown argument: {other:?}")),
        }
    }
    if parsed.export.is_some() && parsed.capture.is_some() {
        return Err("--export runs headless and cannot be combined with --capture".to_string());
    }
    if parsed.open.is_some() && parsed.new_project {
        return Err("--open and --new are mutually exclusive".to_string());
    }
    if parsed.script.is_some() && parsed.capture.is_some() {
        return Err("--script and --capture cannot be combined".to_string());
    }
    if parsed.script.is_some() && parsed.export.is_some() {
        return Err(
            "--script runs the window and cannot be combined with headless --export".to_string(),
        );
    }
    if parsed.capture_dir.is_some() && parsed.script.is_none() {
        return Err("--capture-dir needs --script".to_string());
    }
    if parsed.demo && parsed.has_project_flags() {
        return Err(
            "--demo is the read-only demo shell and cannot be combined with --open/--new/--import/--append/--select/--split/--marker/--trim/--save/--export; omit --demo for the real editor".to_string(),
        );
    }
    Ok(parsed)
}

/// Parses `--export-reframe X,Y` (two crop-centre fractions in 0…1).
fn parse_reframe(spec: &str) -> Result<(f64, f64), String> {
    let (x, y) = spec
        .split_once(',')
        .ok_or_else(|| format!("--export-reframe expects X,Y, got {spec:?}"))?;
    let parse = |text: &str, axis: &str| -> Result<f64, String> {
        let number: f64 = text
            .trim()
            .parse()
            .map_err(|_| format!("--export-reframe {axis} is not a number: {spec:?}"))?;
        if !number.is_finite() || !(0.0..=1.0).contains(&number) {
            return Err(format!(
                "--export-reframe {axis} must be within 0..=1, got {number}"
            ));
        }
        Ok(number)
    };
    Ok((parse(x, "X")?, parse(y, "Y")?))
}

fn parse_trim(spec: &str) -> Result<TrimSpec, String> {
    let mut parts = spec.splitn(3, ':');
    let clip_s = parts.next().unwrap_or_default();
    let side = parts.next().unwrap_or_default();
    let to_s = parts.next().unwrap_or_default();
    if side.is_empty() || to_s.is_empty() {
        return Err(format!(
            "--trim expects <clip>:<head|tail>:<to>, got {spec:?}"
        ));
    }
    let clip: usize = clip_s
        .parse()
        .map_err(|_| format!("--trim clip is not an index: {spec:?}"))?;
    let edge = match side {
        "head" => TrimSide::Head,
        "tail" => TrimSide::Tail,
        other => return Err(format!("--trim edge must be head or tail, got {other:?}")),
    };
    let to: f64 = to_s
        .parse()
        .map_err(|_| format!("--trim time is not a number: {spec:?}"))?;
    if !(to.is_finite() && to >= 0.0) {
        return Err(format!(
            "--trim needs a finite, non-negative time: {spec:?}"
        ));
    }
    Ok(TrimSpec { clip, edge, to })
}

/// The capture handed to the async task: the window task and the parsed CLI.
#[cfg(feature = "evidence")]
pub struct CaptureRun {
    pub opened: gpui::Task<gpui::Result<gpui::WindowHandle<crate::content::Workspace>>>,
    pub args: Args,
}

/// Stops the backend's workers before the process exits. `process::exit`
/// is kept because the capture must hand a meaningful exit code (0/1/3/4/5)
/// back to the scripts, which `cx.quit()` cannot do; the backend is shut
/// down first so no worker outlives the process abruptly.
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
            #[cfg(not(target_os = "macos"))]
            let _ = window;
        });

        // The display link does not run for an occluded window (locked
        // session), so frames are drawn by hand. The first decodes take a
        // few seconds (filmstrips and waveforms over the files), so the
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
        let Some(path) = args.capture else {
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
        if args.stats {
            let stats = cx.update(|cx| {
                cx.try_global::<crate::content::ShellGlobal>()
                    .and_then(|shell| {
                        shell
                            .backend
                            .with(|backend| backend.snapshot().player_stats)
                    })
            });
            match stats {
                Some(s) => eprintln!(
                    "editroom-app: stats frames_shown={} frames_late={} audio_underruns={} lateness_p50={:.1}ms p95={:.1}ms",
                    s.frames_shown,
                    s.frames_late,
                    s.audio_underruns,
                    s.lateness_p50_ms,
                    s.lateness_p95_ms
                ),
                None => eprintln!("editroom-app: stats: no player open"),
            }
        }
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
            parsed.capture.as_deref(),
            Some(std::path::Path::new("out.png"))
        );
        assert_eq!(parsed.size, Some((1714.0, 1021.0)));
        assert_eq!(parsed.at, Some(15.3));
        assert_eq!(parsed.zoom, Some(4.0));
        assert_eq!(parsed.backend_choice(), BackendChoice::Editor);
    }

    #[test]
    fn parse_args_without_capture_parses_project_flags() {
        let parsed = parse_args_from(args(&[
            "--open",
            "cut.room",
            "--import",
            "a.mp4",
            "--import",
            "b.m4a",
            "--append",
            "--select",
            "1",
            "--split",
            "2.5",
            "--marker",
            "3:Intro",
            "--trim",
            "0:tail:1.5",
            "--save",
            "out.room",
            "--export",
            "out.mp4",
        ]))
        .unwrap();
        assert_eq!(
            parsed.open.as_deref(),
            Some(std::path::Path::new("cut.room"))
        );
        assert_eq!(parsed.imports.len(), 2);
        assert!(parsed.append);
        assert_eq!(parsed.select, Some(1));
        assert_eq!(parsed.split, Some(2.5));
        assert_eq!(parsed.markers, vec![(3.0, "Intro".to_string())]);
        assert_eq!(
            parsed.trim,
            Some(TrimSpec {
                clip: 0,
                edge: TrimSide::Tail,
                to: 1.5
            })
        );
        assert_eq!(
            parsed.save.as_deref(),
            Some(std::path::Path::new("out.room"))
        );
        assert_eq!(
            parsed.export.as_deref(),
            Some(std::path::Path::new("out.mp4"))
        );
        assert!(!parsed.overwrite, "overwrite is opt-in");
        assert_eq!(parsed.backend_choice(), BackendChoice::Editor);
        assert!(parsed.is_headless());
        let overwrite = parse_args_from(args(&[
            "--open",
            "a.room",
            "--export",
            "out.mp4",
            "--overwrite",
        ]))
        .unwrap();
        assert!(overwrite.overwrite);
    }

    #[test]
    fn parse_args_accepts_demo_capture_and_play() {
        let parsed = parse_args_from(args(&[
            "--demo",
            "--capture",
            "a.png",
            "--at",
            "15",
            "--play",
        ]))
        .unwrap();
        assert!(parsed.demo);
        assert!(parsed.play);
        assert_eq!(
            parsed.capture.as_deref(),
            Some(std::path::Path::new("a.png"))
        );
        assert_eq!(parsed.backend_choice(), BackendChoice::Demo);
    }

    #[test]
    fn default_start_is_the_real_editor_and_demo_is_explicit_only() {
        let parsed = parse_args_from(args(&[])).unwrap();
        assert_eq!(parsed.backend_choice(), BackendChoice::Editor);
        assert!(!parsed.demo);
        let demo = parse_args_from(args(&["--demo"])).unwrap();
        assert_eq!(demo.backend_choice(), BackendChoice::Demo);
        // --demo cannot silently swallow project or export flags.
        for conflict in [
            vec!["--demo", "--open", "a.room"],
            vec!["--demo", "--new"],
            vec!["--demo", "--import", "a.mp4"],
            vec!["--demo", "--append"],
            vec!["--demo", "--split", "1"],
            vec!["--demo", "--marker", "1:M"],
            vec!["--demo", "--select", "0"],
            vec!["--demo", "--trim", "0:tail:1"],
            vec!["--demo", "--save", "x.room"],
            vec!["--demo", "--export", "x.mp4"],
        ] {
            let err = parse_args_from(args(&conflict))
                .expect_err(&format!("--demo must reject {conflict:?}"));
            assert!(err.contains("--demo"), "{err}");
        }
        // Capture options stay valid with --demo.
        assert!(parse_args_from(args(&["--demo", "--capture", "a.png", "--at", "1"])).is_ok());
    }

    #[test]
    fn parse_args_rejects_missing_and_invalid_values() {
        assert!(parse_args_from(args(&["--capture"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--size", "wide"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--size", "0x10"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--size"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--at", "soon"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--at", "-1"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--zoom", "0"])).is_err());
        assert!(parse_args_from(args(&["--capture", "a.png", "--zoom"])).is_err());
        assert!(parse_args_from(args(&["--no-such-flag"])).is_err());
        assert!(parse_args_from(args(&["--open"])).is_err());
        assert!(parse_args_from(args(&["--open", "a.room", "--new"])).is_err());
        assert!(parse_args_from(args(&["--marker", "12"])).is_err());
        assert!(parse_args_from(args(&["--marker", "x:y"])).is_err());
        assert!(parse_args_from(args(&["--trim", "0:middle:1"])).is_err());
        assert!(parse_args_from(args(&["--trim", "0:head"])).is_err());
        assert!(parse_args_from(args(&["--select", "x"])).is_err());
        // --export is headless and cannot be paired with --capture.
        assert!(parse_args_from(args(&["--export", "a.mp4", "--capture", "b.png"])).is_err());
        // --export-vertical is the original's export-sheet flag; --export-reframe
        // takes an X,Y centre within 0..=1 (the demo shell refuses both).
        let vertical = parse_args_from(args(&["--open", "p.room", "--export-vertical"]))
            .expect("--export-vertical");
        assert!(vertical.export_vertical);
        assert_eq!(vertical.export_reframe, None);
        let centred = parse_args_from(args(&["--open", "p.room", "--export-reframe", "0.3,0.5"]))
            .expect("--export-reframe");
        assert_eq!(centred.export_reframe, Some((0.3, 0.5)));
        assert!(parse_args_from(args(&["--export-reframe", "0.3"])).is_err());
        assert!(parse_args_from(args(&["--export-reframe", "1.5,0.5"])).is_err());
        assert!(parse_args_from(args(&["--export-reframe", "x,0.5"])).is_err());
        assert!(parse_args_from(args(&["--demo", "--export-vertical"])).is_err());
    }
}

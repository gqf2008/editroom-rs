//! GPUI side of the spike: one window, one canvas, one image per display
//! refresh.
//!
//! The view never blocks. Every refresh it decides what to show, calls
//! `Window::paint_image` (this is where GPUI copies the frame to the GPU) and
//! records the timings that make up the result row.

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Context, Corners, Menu, MenuItem,
    Pixels, Render, RenderImage, TitlebarOptions, Window, WindowBounds, WindowOptions, actions,
    canvas, div, point, prelude::*, px, rgb, size,
};
use gpui_platform::application;
use image::RgbaImage;
use smallvec::SmallVec;

use crate::args::{Args, Mode};
use crate::decoder::DecodedFrame;
use crate::stats::Samples;
use crate::sysinfo::{process_cpu_time, videotoolbox_service_cpu};

actions!(spike, [Quit]);

const STATUS_BAR_HEIGHT: f32 = 28.0;
const TITLE_BAR_HEIGHT: f32 = 28.0;

/// Samples taken per painted frame during the measured window.
#[derive(Clone, Debug, Default)]
pub struct FrameSamples {
    /// `paint_image` call: GPUI's CPU -> GPU copy of the frame.
    pub paint: Samples,
    /// Start of `render` to the end of `paint_image`: GPUI's frame budget used.
    pub frame: Samples,
    /// Between two consecutive paints: the refresh period, hitches included.
    pub interval: Samples,
    /// Decode finished to the frame's `paint_image` returning.
    pub pipeline: Samples,
    /// Timeline clock minus the frame's pts when it is painted (`realtime`).
    pub lateness: Samples,
    /// `Window::render_to_image`: the GPU render of the frame plus the pixel
    /// read-back (`offscreen` only; live modes present instead).
    pub render: Samples,
    /// Allocation of the synthetic frame (`upload`, `offscreen`).
    pub alloc: Samples,
    /// Scaler time of the frames that were shown, as reported by the decoder.
    pub sws: Samples,
    /// Packing time of the frames that were shown, as reported by the decoder.
    pub pack: Samples,
    /// Hardware readback time of the frames that were shown (0 for software).
    pub readback: Samples,
}

/// How the frames reached (or failed to reach) the screen.
pub struct Environment {
    pub scale_factor: f32,
    pub refresh_hz: Option<f64>,
    /// Canvas size in device pixels, i.e. what the GPU has to fill.
    pub canvas_px: (u32, u32),
    /// Share of measured frames during which the window was the active one.
    pub window_active_ratio: Option<f64>,
    /// The watchdog, not the measured window, ended the run.
    pub timed_out: bool,
}

/// The UI side of a finished run, with no locks attached.
pub struct Outcome {
    pub env: Environment,
    /// Wall time between the first and the last counted paint.
    pub measured_s: f64,
    pub vsyncs: u64,
    pub shown: u64,
    pub dropped: u64,
    /// Frames superseded before display inside the measured window only.
    pub dropped_window: u64,
    pub received: u64,
    pub samples: FrameSamples,
    /// Process CPU time and wall time spent inside the measured window.
    pub cpu_window: Option<(Duration, Duration)>,
    /// CPU of the system's VTDecoderXPCService processes over that window.
    pub xpc_cpu: Option<Duration>,
    pub first_paint: Option<Instant>,
    pub pace_fps: f64,
    /// Paced runs: ticks whose frame was still being produced when the next tick fell due.
    pub missed: u64,
    /// Paced runs: ticks that the timer delivered more than a quarter period late.
    pub late_ticks: u64,
}

/// Timestamps of one frame, kept after the pixels moved on.
#[derive(Clone, Copy)]
struct FrameMeta {
    pts: f64,
    done: Instant,
    sws_ms: f64,
    pack_ms: f64,
    readback_ms: f64,
}

/// A frame chosen for this refresh.
struct Shown {
    image: Arc<RenderImage>,
    meta: FrameMeta,
}

impl From<DecodedFrame> for Shown {
    fn from(frame: DecodedFrame) -> Self {
        Self {
            image: frame.image,
            meta: FrameMeta {
                pts: frame.pts,
                done: frame.done,
                sws_ms: frame.sws_ms,
                pack_ms: frame.pack_ms,
                readback_ms: frame.readback_ms,
            },
        }
    }
}

/// Everything the paint callback touches, behind one lock.
pub struct RunState {
    pub args: Args,
    pub stop: Arc<AtomicBool>,
    rx: Option<Receiver<DecodedFrame>>,
    frame_size: (u32, u32),

    // Timeline bookkeeping.
    clock_origin: Option<Instant>,
    last_pts: Option<f64>,
    /// Newest decoded frame whose pts is still in the future (`realtime`).
    held: Option<DecodedFrame>,
    synth_sequence: u64,

    // Measurement window.
    first_paint: Option<Instant>,
    measure_from: Option<Instant>,
    measure_until: Option<Instant>,
    ended: Option<Instant>,
    previous_paint: Option<Instant>,
    /// When the last paint callback ran, measured window or not.
    last_paint: Option<Instant>,
    /// Whether the last paint fell inside the measured window.
    last_counted: bool,
    /// CPU at the first counted paint; `cpu_last` / `wall_last` at the newest.
    cpu_first: Option<Duration>,
    cpu_last: Duration,
    xpc_first: Option<Duration>,
    xpc_last: Option<Duration>,
    xpc_sampled_at: Option<Instant>,
    wall_first: Option<Instant>,
    wall_last: Instant,

    // Counters.
    pub received: u64,
    pub shown: u64,
    /// Frames that were due but were replaced by a newer one before any paint.
    pub dropped: u64,
    /// The same, counted only inside the measured window (whole process
    /// life otherwise): the drop rate of playback.
    pub dropped_window: u64,
    /// Drops counted by the select of the current paint, folded into
    /// `dropped_window` when that paint is inside the measured window.
    drops_this_select: u64,
    pub vsyncs: u64,
    pub samples: FrameSamples,
    active_frames: u64,

    // Environment.
    pub scale_factor: f32,
    pub refresh_hz: Option<f64>,
    pub canvas_px: (u32, u32),
    pub timed_out: bool,
    /// Frames per second of the timer grid (`--pace-fps`), 0 = unpaced.
    pub pace_fps: f64,
    /// Paced runs: frames that were still being produced when their slot had ended.
    pub missed: u64,
    late_ticks: u64,
    /// Tick period of a paced run; also the lead the frame choice looks ahead.
    pace_interval: Option<Duration>,
    last_ready: Option<Instant>,
    status_line: String,
    status_updated: Option<Instant>,
    /// Where to save one rendered frame (`offscreen`), and whether it was saved.
    png: Option<std::path::PathBuf>,
    png_saved: bool,
}

impl RunState {
    fn new(
        args: Args,
        stop: Arc<AtomicBool>,
        rx: Option<Receiver<DecodedFrame>>,
        frame_size: (u32, u32),
    ) -> Self {
        let png = args.png.clone();
        let pace_fps = args.pace_fps;
        Self {
            args,
            stop,
            rx,
            frame_size,
            clock_origin: None,
            last_pts: None,
            held: None,
            synth_sequence: 0,
            first_paint: None,
            measure_from: None,
            measure_until: None,
            ended: None,
            previous_paint: None,
            last_paint: None,
            last_counted: false,
            cpu_first: None,
            cpu_last: Duration::ZERO,
            xpc_first: None,
            xpc_last: None,
            xpc_sampled_at: None,
            wall_first: None,
            wall_last: Instant::now(),
            received: 0,
            shown: 0,
            dropped: 0,
            dropped_window: 0,
            drops_this_select: 0,
            vsyncs: 0,
            samples: FrameSamples::default(),
            active_frames: 0,
            scale_factor: 1.0,
            refresh_hz: None,
            canvas_px: (0, 0),
            timed_out: false,
            status_line: String::new(),
            status_updated: None,
            pace_fps,
            missed: 0,
            late_ticks: 0,
            pace_interval: (pace_fps > 0.0).then(|| Duration::from_secs_f64(1.0 / pace_fps)),
            last_ready: None,
            png,
            png_saved: false,
        }
    }

    fn timeline_clock(&self, now: Instant) -> f64 {
        now.duration_since(self.clock_origin.unwrap_or(now))
            .as_secs_f64()
    }

    /// Decides which image this refresh shows. `None` keeps the current one.
    fn select(&mut self, now: Instant) -> Option<Shown> {
        self.drops_this_select = 0;
        match self.args.mode {
            Mode::Upload => Some(self.synthetic_frame()),
            Mode::Realtime => self.select_realtime(now, Duration::ZERO),
            Mode::Max => self.select_newest(),
            Mode::Offscreen => match (&self.rx, self.pace_interval) {
                (None, _) => Some(self.synthetic_frame()),
                // Emulated playback: frames are chosen by timestamp against
                // the clock, exactly as in `realtime`, so the decoder is
                // throttled by the queue and only decodes what can be shown.
                (Some(_), Some(interval)) => self.select_realtime(now, interval / 2),
                (Some(_), None) => self.select_newest(),
            },
            Mode::Decode | Mode::Seek | Mode::Multi => None,
        }
    }

    /// A brand-new frame every refresh, so GPUI has to upload each one.
    fn synthetic_frame(&mut self) -> Shown {
        let (width, height) = self.frame_size;
        let started = Instant::now();
        let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
        bytes.resize(bytes.capacity(), self.synth_sequence as u8);
        self.synth_sequence = self.synth_sequence.wrapping_add(1);
        let done = Instant::now();
        self.samples.alloc.push(millis(done - started));
        let image =
            RgbaImage::from_raw(width, height, bytes).expect("synthetic frame size is valid");
        Shown {
            image: Arc::new(RenderImage::new(SmallVec::from_elem(
                image::Frame::new(image),
                1,
            ))),
            meta: FrameMeta {
                pts: 0.0,
                done,
                sws_ms: 0.0,
                pack_ms: 0.0,
                readback_ms: 0.0,
            },
        }
    }

    /// `--mode max`: everything decoded since the last refresh, newest wins.
    fn select_newest(&mut self) -> Option<Shown> {
        let mut newest: Option<DecodedFrame> = None;
        while let Ok(frame) = self.rx.as_ref()?.try_recv() {
            self.received += 1;
            if newest.replace(frame).is_some() {
                self.dropped += 1;
                self.drops_this_select += 1;
            }
        }
        newest.map(Shown::from)
    }

    /// Real-time pacing: the timeline clock starts with the first frame; a
    /// frame is due once the clock has passed its pts. `lead` lets frames that
    /// fall due within the first part of the tick show on this tick instead of
    /// the next, which is what keeps 30 fps content on a 60 Hz grid from
    /// flickering between repeats and skips.
    fn select_realtime(&mut self, now: Instant, lead: Duration) -> Option<Shown> {
        let rx = self.rx.as_ref()?;
        let mut due: Option<DecodedFrame> = None;
        loop {
            let next = match self.held.take() {
                Some(frame) => Some(frame),
                None => match rx.try_recv() {
                    Ok(frame) => {
                        self.received += 1;
                        Some(frame)
                    }
                    Err(_) => None,
                },
            };
            let Some(frame) = next else { break };
            // The clip loops: an earlier pts than before means it restarted.
            if self.clock_origin.is_none()
                || self.last_pts.is_some_and(|last| frame.pts < last - 0.5)
            {
                self.clock_origin = Some(now - Duration::from_secs_f64(frame.pts.max(0.0)));
            }
            self.last_pts = Some(frame.pts);
            if frame.pts <= self.timeline_clock(now) + lead.as_secs_f64() {
                if due.is_some() {
                    self.dropped += 1;
                    self.drops_this_select += 1;
                }
                due = Some(frame);
            } else {
                self.held = Some(frame);
                break;
            }
        }
        due.map(Shown::from)
    }

    /// Records one paint. Returns `true` when the measured window just ended.
    fn record(
        &mut self,
        started: Instant,
        paint_done: Instant,
        render_started: Instant,
        paint_ms: f64,
        shown: Option<FrameMeta>,
        window_active: bool,
    ) -> bool {
        let first = *self.first_paint.get_or_insert(started);
        self.last_paint = Some(started);
        let measure_from = first + Duration::from_secs_f64(self.args.warmup);
        let measure_until = measure_from + Duration::from_secs_f64(self.args.seconds);
        let from = *self.measure_from.get_or_insert(measure_from);
        let until = *self.measure_until.get_or_insert(measure_until);
        self.last_counted = false;
        self.refresh_status(started, from);
        if started < from {
            return false;
        }
        if started >= until {
            if self.ended.is_none() {
                self.ended = Some(until);
                return true;
            }
            return false;
        }
        self.last_counted = true;
        self.dropped_window += self.drops_this_select;
        self.vsyncs += 1;
        self.active_frames += u64::from(window_active);
        let cpu = process_cpu_time();
        if self.cpu_first.is_none() {
            self.cpu_first = Some(cpu);
            self.wall_first = Some(started);
            if self.args.hwaccel == crate::args::HwAccel::VideoToolbox {
                self.xpc_first = videotoolbox_service_cpu();
                self.xpc_last = self.xpc_first;
                self.xpc_sampled_at = Some(started);
            }
        }
        self.cpu_last = cpu;
        // Scanning the process table costs a few hundred microseconds, so
        // the service is sampled twice a second, not every frame.
        if self.args.hwaccel == crate::args::HwAccel::VideoToolbox
            && self
                .xpc_sampled_at
                .is_none_or(|at| started.duration_since(at) >= Duration::from_millis(500))
        {
            self.xpc_last = videotoolbox_service_cpu();
            self.xpc_sampled_at = Some(started);
        }
        self.wall_last = started;
        if let Some(previous) = self.previous_paint.replace(started) {
            self.samples.interval.push(millis(started - previous));
        }
        self.samples.frame.push(millis(paint_done - render_started));
        let Some(shown) = shown else {
            return false;
        };
        self.samples.paint.push(paint_ms);
        self.samples.pipeline.push(millis(paint_done - shown.done));
        // Live and emulated playback: how far the timeline clock is ahead of
        // the frame it shows. The grid counters of a paced run watch the
        // ticks; a decode that steadily runs a few frames behind the clock
        // would keep every one of them clean.
        if self.args.mode == Mode::Realtime || self.pace_interval.is_some() {
            self.samples
                .lateness
                .push((self.timeline_clock(started) - shown.pts) * 1000.0);
        }
        self.samples.sws.push(shown.sws_ms);
        self.samples.pack.push(shown.pack_ms);
        self.samples.readback.push(shown.readback_ms);
        self.shown += 1;
        false
    }

    /// Live numbers for the window's status bar, refreshed four times a second.
    fn refresh_status(&mut self, now: Instant, measure_from: Instant) {
        if self
            .status_updated
            .is_some_and(|at| now - at < Duration::from_millis(250))
        {
            return;
        }
        self.status_updated = Some(now);
        let fps = |count: u64| {
            count as f64
                / now
                    .saturating_duration_since(measure_from)
                    .as_secs_f64()
                    .max(0.001)
        };
        self.status_line = format!(
            "editroom-rs · spike A · {} · {}x{} · shown {:.1} fps · refresh {:.1} fps · dropped {}",
            self.args.mode.name(),
            self.frame_size.0,
            self.frame_size.1,
            fps(self.shown),
            fps(self.vsyncs),
            self.dropped
        );
    }

    fn status_line(&self) -> String {
        self.status_line.clone()
    }

    fn environment(&self) -> Environment {
        Environment {
            scale_factor: self.scale_factor,
            refresh_hz: self.refresh_hz,
            canvas_px: self.canvas_px,
            window_active_ratio: (self.vsyncs > 0)
                .then(|| self.active_frames as f64 / self.vsyncs as f64),
            timed_out: self.timed_out,
        }
    }

    /// Paced runs: the timer fired for the tick due at `slot`.
    fn tick(&mut self, slot: Instant) {
        if self.last_ready.is_some_and(|ready| ready > slot) {
            self.missed += 1;
        }
    }

    /// Paced runs: the timer was more than a quarter period late.
    fn tick_late(&mut self) {
        self.late_ticks += 1;
    }

    /// Plain copy of everything the report needs, taken under one lock.
    pub fn outcome(&self) -> Outcome {
        Outcome {
            env: self.environment(),
            measured_s: self
                .ended
                .zip(self.measure_from)
                .map_or(0.0, |(end, from)| end.duration_since(from).as_secs_f64()),
            vsyncs: self.vsyncs,
            shown: self.shown,
            dropped: self.dropped,
            dropped_window: self.dropped_window,
            received: self.received,
            samples: self.samples.clone(),
            cpu_window: self.cpu_first.zip(self.wall_first).map(|(cpu, wall)| {
                (
                    self.cpu_last.saturating_sub(cpu),
                    self.wall_last.duration_since(wall),
                )
            }),
            xpc_cpu: self
                .xpc_first
                .zip(self.xpc_last)
                .map(|(before, after)| after.saturating_sub(before)),
            first_paint: self.first_paint,
            pace_fps: self.pace_fps,
            missed: self.missed,
            late_ticks: self.late_ticks,
        }
    }
}

/// A live window that produces no frame for this long is not being refreshed.
const STALL_LIMIT: Duration = Duration::from_secs(5);

/// Watchdog so a window that stops being refreshed ends the run instead of
/// hanging. Under a locked session or a sleeping display the window is
/// occluded, GPUI pauses its display link and no frame ever arrives.
///
fn spawn_watchdog(cx: &mut App, shared: Arc<Mutex<RunState>>, deadline: Instant, finish: Finish) {
    let first_seen = Instant::now();
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let (last_frame, over) = {
                let state = shared.lock().expect("run state poisoned");
                (state.last_paint, state.ended.is_some())
            };
            if over {
                return;
            }
            let stalled = last_frame.unwrap_or(first_seen) + STALL_LIMIT;
            let give_up_at = if stalled < deadline {
                stalled
            } else {
                deadline
            };
            if Instant::now() >= give_up_at {
                shared.lock().expect("run state poisoned").timed_out = true;
                cx.update(|_cx| finish());
                return;
            }
        }
    })
    .detach();
}

/// Reports the run once, then ends the process with the exit code `on_finish`
/// returns.
///
/// Quitting a GPUI app on macOS terminates the process from inside the run
/// loop, so nothing after `Application::run` executes and the exit code would
/// always be 0. The result is therefore reported here, before the process ends.
type Finish = Arc<dyn Fn() + 'static>;

fn make_finish<F>(shared: Arc<Mutex<RunState>>, on_finish: Arc<Mutex<Option<F>>>) -> Finish
where
    F: FnOnce(Outcome) -> i32 + 'static,
{
    Arc::new(move || {
        // The last paint and the watchdog may both ask; only the first one reports.
        if let Some(on_finish) = on_finish.lock().expect("finish callback poisoned").take() {
            let outcome = {
                let mut state = shared.lock().expect("run state poisoned");
                state.stop.store(true, Ordering::Relaxed);
                state.timed_out |= state.ended.is_none();
                state.outcome()
            };
            let code = on_finish(outcome);
            let _ = std::io::stdout().flush();
            std::process::exit(code);
        }
    })
}

/// Runs the GUI until the measured window is over (or the watchdog fires).
///
/// `on_finish` runs exactly once, on the main thread, and its return value
/// becomes the process exit code: the process ends inside this call, because
/// GPUI does not return from its run loop on quit.
pub fn run<F>(
    args: Args,
    stop: Arc<AtomicBool>,
    rx: Option<Receiver<DecodedFrame>>,
    frame_size: (u32, u32),
    on_finish: F,
) -> anyhow::Result<()>
where
    F: FnOnce(Outcome) -> i32 + 'static,
{
    let deadline = Instant::now() + args.hard_deadline();
    let is_offscreen = args.mode == Mode::Offscreen;
    let shared = Arc::new(Mutex::new(RunState::new(args, stop, rx, frame_size)));
    let on_finish: Arc<Mutex<Option<F>>> = Arc::new(Mutex::new(Some(on_finish)));
    application().run(move |cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![Menu {
            name: "spike-a-video".into(),
            items: vec![MenuItem::action("Quit", Quit)],
            disabled: false,
        }]);
        cx.activate(true);
        let finish = make_finish(shared.clone(), on_finish.clone());
        // Cmd-Q or the window's close box before the run is over.
        cx.on_app_quit({
            let finish = finish.clone();
            move |_| {
                finish();
                std::future::ready(())
            }
        })
        .detach();
        spawn_watchdog(cx, shared.clone(), deadline, finish.clone());

        // Retina assumption for the initial size; the canvas letterboxes, so a
        // wrong guess costs sharpness, never correctness.
        let assumed_scale = if cfg!(target_os = "macos") { 2.0 } else { 1.0 };
        let width = frame_size.0 as f32 / assumed_scale;
        let height = frame_size.1 as f32 / assumed_scale + TITLE_BAR_HEIGHT + STATUS_BAR_HEIGHT;
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("editroom-rs · spike A".into()),
                    ..Default::default()
                }),
                focus: true,
                ..Default::default()
            },
            {
                let shared = shared.clone();
                let finish = finish.clone();
                move |_, cx| {
                    cx.new(|_| SpikeView {
                        shared,
                        finish,
                        // Only a live window is paced by the display link.
                        live: !is_offscreen,
                    })
                }
            },
        );
        if is_offscreen {
            let shared = shared.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                let handle: AnyWindowHandle = match opened.await {
                    Ok(handle) => handle.into(),
                    Err(error) => {
                        eprintln!("spike-a-video: cannot open the window: {error}");
                        return;
                    }
                };
                // Unpaced: frames back to back. Paced (`--pace-fps`): one
                // frame per timer tick, the way a display refresh would pace
                // it; ticks are emulated refreshes.
                let interval = {
                    let state = shared.lock().expect("run state poisoned");
                    state.pace_interval
                };
                let mut next = Instant::now();
                loop {
                    if let Some(interval) = interval {
                        next += interval;
                        let sleep = next.saturating_duration_since(Instant::now());
                        cx.background_executor().timer(sleep).await;
                        let mut state = shared.lock().expect("run state poisoned");
                        state.tick(next);
                        // A late tick starts a new grid instead of catching up.
                        if Instant::now() > next + interval / 4 {
                            state.tick_late();
                            next = Instant::now();
                        }
                    }
                    let again = cx.update_window(handle, |_, window, cx| {
                        offscreen_step(window, cx, &shared, interval.is_some())
                    });
                    if !matches!(again, Ok(true)) {
                        return;
                    }
                }
            })
            .detach();
        } else {
            opened.detach_and_log_err(cx);
        }
    });
    Ok(())
}

/// Returns `false` once the measured window is over.
///
/// Paced runs stop after the draw: the pixel read-back below is measurement
/// overhead that real playback does not have (and that would not fit a 60 Hz
/// grid at 4K). The frame is complete once GPUI has drawn and uploaded it.
fn offscreen_step(
    window: &mut Window,
    cx: &mut App,
    shared: &Arc<Mutex<RunState>>,
    paced: bool,
) -> bool {
    // Nothing marks the view dirty between steps, so ask for a full redraw;
    // otherwise GPUI reuses the previous frame's paint.
    window.refresh();
    let _ = window.draw(cx);
    let drawn = Instant::now();
    if paced {
        let mut state = shared.lock().expect("run state poisoned");
        state.last_ready = Some(drawn);
        return state.ended.is_none();
    }
    let rendering = Instant::now();
    let rendered = window.render_to_image();
    let render_ms = millis(rendering.elapsed());
    let mut state = shared.lock().expect("run state poisoned");
    match rendered {
        // Only frames inside the measured window count, like every other stage.
        Ok(image) => {
            if state.last_counted {
                state.samples.render.push(render_ms);
            }
            // A frame from the middle of the run, to look at what was drawn.
            if state.shown == 60
                && let Some(path) = state.png.clone()
                && !state.png_saved
            {
                match image.save(&path) {
                    Ok(()) => state.png_saved = true,
                    Err(error) => {
                        eprintln!("spike-a-video: cannot save {}: {error}", path.display())
                    }
                }
            }
        }
        Err(error) => {
            eprintln!("spike-a-video: render_to_image failed: {error:#}");
            return false;
        }
    }
    if state.last_counted {
        state.last_ready = Some(Instant::now());
    }
    state.ended.is_none()
}

struct SpikeView {
    shared: Arc<Mutex<RunState>>,
    /// Reports the run and quits; called when the measured window is over.
    finish: Finish,
    /// `realtime`, `max`, `upload`: frames come from the display link.
    live: bool,
}

impl Render for SpikeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Live modes: keep the display link running, one paint per refresh.
        // Offscreen mode must not: with an unlocked session the display link
        // would add paints of its own next to the timer's.
        if self.live {
            window.request_animation_frame();
        }
        let render_started = Instant::now();
        let status = {
            let mut state = self.shared.lock().expect("run state poisoned");
            state.scale_factor = window.scale_factor();
            state.refresh_hz = window
                .refresh_interval(cx)
                .map(|interval| 1.0 / interval.as_secs_f64());
            state.status_line()
        };
        let shared = self.shared.clone();
        let finish = self.finish.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x101214))
            .text_color(rgb(0xe8e9ec))
            .child(
                div().flex_1().min_h_0().child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, cx| {
                            paint(&shared, bounds, render_started, window, cx, &finish);
                        },
                    )
                    .size_full(),
                ),
            )
            .child(
                div()
                    .h(px(STATUS_BAR_HEIGHT))
                    .flex()
                    .items_center()
                    .px_3()
                    .text_xs()
                    .bg(rgb(0x26292f))
                    .child(status),
            )
    }
}

/// One display refresh: choose the frame, hand it to GPUI, record timings.
fn paint(
    shared: &Arc<Mutex<RunState>>,
    bounds: Bounds<Pixels>,
    render_started: Instant,
    window: &mut Window,
    cx: &mut App,
    finish: &Finish,
) {
    let started = Instant::now();
    let selected = {
        let mut state = shared.lock().expect("run state poisoned");
        state.canvas_px = (
            (f32::from(bounds.size.width) * state.scale_factor).round() as u32,
            (f32::from(bounds.size.height) * state.scale_factor).round() as u32,
        );
        state.select(started)
    };

    let mut paint_ms = 0.0;
    let mut meta = None;
    if let Some(shown) = selected {
        let image_bounds = contain(
            bounds,
            shared.lock().expect("run state poisoned").frame_size,
        );
        let painting = Instant::now();
        window
            .paint_image(
                image_bounds,
                image_bounds,
                Corners::default(),
                shown.image,
                0,
                false,
            )
            .expect("frame index 0 is valid for a single-frame RenderImage");
        paint_ms = millis(painting.elapsed());
        meta = Some(shown.meta);
    }

    let paint_done = Instant::now();
    let active = window.is_window_active();
    let quit = {
        let mut state = shared.lock().expect("run state poisoned");
        state.record(started, paint_done, render_started, paint_ms, meta, active)
    };
    if quit {
        // Deferred out of the frame: the report joins the decoder thread.
        let finish = finish.clone();
        cx.defer(move |_cx| finish());
    }
}

/// `ObjectFit::Contain`: the largest rect with the frame's aspect inside `bounds`.
fn contain(bounds: Bounds<Pixels>, frame_size: (u32, u32)) -> Bounds<Pixels> {
    let frame_w = frame_size.0 as f32;
    let frame_h = frame_size.1 as f32;
    let scale =
        (f32::from(bounds.size.width) / frame_w).min(f32::from(bounds.size.height) / frame_h);
    let size = size(px(frame_w * scale), px(frame_h * scale));
    let origin = point(
        bounds.origin.x + (bounds.size.width - size.width) / 2.0,
        bounds.origin.y + (bounds.size.height - size.height) / 2.0,
    );
    Bounds { origin, size }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

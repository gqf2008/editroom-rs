//! GPUI side of the timeline-canvas spike: one window, one canvas that draws
//! a 6-track timeline (3 video + 3 audio), and a playhead dragged across it
//! every frame.
//!
//! Drawing goes through `window.paint_quad` / `paint_path` and shaped text,
//! the same primitives the product timeline canvas uses
//! (`crates/editroom-app/src/timeline/lanes.rs`). Nothing here touches the
//! product crate; the spike is a standalone measurement program.
//!
//! Two drivers:
//! - `offscreen`: a real GPUI window drawn and rendered without waiting for
//!   a display refresh (works behind a locked session). Paced (`--pace-fps`)
//!   it emulates the refresh grid and skips the read-back; unpaced it runs
//!   frames back to back including `render_to_image`.
//! - `live`: the window's display link drives `Render::render`, one frame
//!   per refresh (needs an unlocked session).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Context, Corners, Font, Hsla, Menu,
    MenuItem, Pixels, Render, SharedString, TextAlign, TextRun, TitlebarOptions, Window,
    WindowBounds, WindowOptions, actions, canvas, div, point, prelude::*, px, rgb, size,
};
use gpui_platform::application;

use crate::args::{Args, Mode, ViewMode};
use crate::model::Timeline;
use crate::report::Samples;
use crate::sysinfo::process_cpu_time;

actions!(spike_timeline, [Quit]);

const STATUS_BAR: f32 = 24.0;
const TITLE_BAR: f32 = 28.0;
/// Left gutter for the track names (V1..V3, A1..A3).
const GUTTER: f32 = 72.0;
const RULER_H: f32 = 24.0;
const TRACK_H: f32 = 52.0;
const CAPTION_H: f32 = 22.0;

/// How the frames reached (or failed to reach) the screen.
pub struct Environment {
    pub scale_factor: f32,
    pub refresh_hz: Option<f64>,
    pub canvas_px: (u32, u32),
    pub window_active_ratio: Option<f64>,
    pub timed_out: bool,
}

/// The UI side of a finished run, with no locks attached.
pub struct Outcome {
    pub env: Environment,
    pub measured_s: f64,
    pub frames: u64,
    pub missed: u64,
    pub late_ticks: u64,
    pub samples: Samples,
    pub cpu_window: Option<(Duration, Duration)>,
    pub first_paint: Option<Instant>,
    pub paints: u64,
    pub drawn_clips: u32,
    pub drawn_quads: u32,
    pub drawn_labels: u32,
}

/// Everything the drawing code and the frame bookkeeping touch.
pub struct RunState {
    pub args: Args,
    pub timeline: Arc<Timeline>,
    /// Playhead position in timeline seconds; advanced every frame.
    pub playhead: f64,
    clock_origin: Option<Instant>,
    first_frame: Option<Instant>,
    measure_from: Option<Instant>,
    measure_until: Option<Instant>,
    ended: Option<Instant>,
    previous: Option<Instant>,
    last_paint: Option<Instant>,
    cpu_first: Option<(Duration, Instant)>,
    cpu_last: Duration,
    wall_last: Instant,
    pub frames: u64,
    pub missed: u64,
    pub late_ticks: u64,
    pub samples: Samples,
    active_frames: u64,
    pub scale_factor: f32,
    pub refresh_hz: Option<f64>,
    pub canvas_px: (u32, u32),
    /// Paint callbacks that ran (the canvas was actually drawn).
    pub paints: u64,
    /// What the last painted frame drew: visible clips, quads and labels.
    pub drawn_clips: u32,
    pub drawn_quads: u32,
    pub drawn_labels: u32,
    pub timed_out: bool,
    png: Option<PathBuf>,
    png_saved: bool,
    status_line: String,
    status_updated: Option<Instant>,
}

impl RunState {
    fn new(args: Args, timeline: Arc<Timeline>) -> Self {
        let png = args.png.clone();
        Self {
            args,
            timeline,
            playhead: 0.0,
            clock_origin: None,
            first_frame: None,
            measure_from: None,
            measure_until: None,
            ended: None,
            previous: None,
            last_paint: None,
            cpu_first: None,
            cpu_last: Duration::ZERO,
            wall_last: Instant::now(),
            frames: 0,
            missed: 0,
            late_ticks: 0,
            samples: Samples::default(),
            active_frames: 0,
            scale_factor: 1.0,
            refresh_hz: None,
            canvas_px: (0, 0),
            paints: 0,
            drawn_clips: 0,
            drawn_quads: 0,
            drawn_labels: 0,
            timed_out: false,
            png,
            png_saved: false,
            status_line: String::new(),
            status_updated: None,
        }
    }

    /// Drags the playhead: a full sweep of the timeline every 5 s, then back.
    fn advance_playhead(&mut self, now: Instant) {
        let origin = *self.clock_origin.get_or_insert(now);
        let elapsed = now.duration_since(origin).as_secs_f64();
        let phase = (elapsed / 5.0) % 2.0;
        let position = if phase <= 1.0 { phase } else { 2.0 - phase };
        self.playhead = position * self.timeline.duration;
    }

    /// Common window bookkeeping for one frame start. Returns
    /// `Some(until)` when `started` is past the measured window (ending the
    /// run), `None` when `started` is before the window.
    fn window_for(&mut self, started: Instant) -> Option<Option<Instant>> {
        let first = *self.first_frame.get_or_insert(started);
        let from = first + Duration::from_secs_f64(self.args.warmup);
        let until = from + Duration::from_secs_f64(self.args.seconds);
        self.measure_from.get_or_insert(from);
        self.measure_until.get_or_insert(until);
        self.last_paint = Some(started);
        if started < from {
            return Some(None);
        }
        if started >= until {
            self.ended.get_or_insert(until);
            return None;
        }
        Some(Some(until))
    }

    fn count_frame(
        &mut self,
        started: Instant,
        frame_ms: f64,
        render_ms: Option<f64>,
        active: bool,
    ) {
        self.frames += 1;
        self.active_frames += u64::from(active);
        let cpu = process_cpu_time();
        if self.cpu_first.is_none() {
            self.cpu_first = Some((cpu, started));
        }
        self.cpu_last = cpu;
        self.wall_last = started;
        if let Some(previous) = self.previous.replace(started) {
            self.samples.interval.push(millis(started - previous));
        }
        self.samples.frame.push(frame_ms);
        if let Some(render) = render_ms {
            self.samples.render.push(render);
            self.samples.total.push(frame_ms + render);
        }
    }

    /// Records one offscreen step (`window.draw`, optionally followed by
    /// `render_to_image`). Returns `true` when the measured window ended.
    fn record_offscreen(
        &mut self,
        started: Instant,
        frame_ms: f64,
        render_ms: Option<f64>,
        active: bool,
    ) -> bool {
        match self.window_for(started) {
            None => true,
            Some(None) => false,
            Some(Some(_)) => {
                self.count_frame(started, frame_ms, render_ms, active);
                false
            }
        }
    }

    /// Records one live frame from `Render::render` start to the end of the
    /// paint callback. Returns `true` when the measured window ended.
    fn record_live(&mut self, started: Instant, done: Instant, active: bool) -> bool {
        let frame_ms = millis(done - started);
        match self.window_for(started) {
            None => true,
            Some(None) => false,
            Some(Some(_)) => {
                self.count_frame(started, frame_ms, None, active);
                false
            }
        }
    }

    fn refresh_status(&mut self, now: Instant) {
        if self
            .status_updated
            .is_some_and(|at| now.duration_since(at) < Duration::from_millis(250))
        {
            return;
        }
        self.status_updated = Some(now);
        self.status_line = format!(
            "editroom-rs · spike C · {} · {} clips · {} view · playhead {:.1} s",
            self.args.mode.name(),
            self.timeline.clips.len(),
            self.args.view.name(),
            self.playhead
        );
    }

    fn should_save_png(&mut self) -> bool {
        self.frames == 60 && self.png.is_some() && !self.png_saved
    }

    fn png_path(&self) -> Option<PathBuf> {
        self.png.clone()
    }

    fn mark_png_saved(&mut self) {
        self.png_saved = true;
    }

    fn environment(&self) -> Environment {
        Environment {
            scale_factor: self.scale_factor,
            refresh_hz: self.refresh_hz,
            canvas_px: self.canvas_px,
            window_active_ratio: (self.frames > 0)
                .then(|| self.active_frames as f64 / self.frames as f64),
            timed_out: self.timed_out,
        }
    }

    fn outcome(&self) -> Outcome {
        Outcome {
            env: self.environment(),
            measured_s: self
                .ended
                .zip(self.measure_from)
                .map_or(0.0, |(end, from)| end.duration_since(from).as_secs_f64()),
            frames: self.frames,
            missed: self.missed,
            late_ticks: self.late_ticks,
            samples: self.samples.clone(),
            cpu_window: self.cpu_first.map(|(cpu, wall)| {
                (
                    self.cpu_last.saturating_sub(cpu),
                    self.wall_last.duration_since(wall),
                )
            }),
            first_paint: self.first_frame,
            paints: self.paints,
            drawn_clips: self.drawn_clips,
            drawn_quads: self.drawn_quads,
            drawn_labels: self.drawn_labels,
        }
    }
}

/// A live window that produces no frame for this long is not being refreshed.
const STALL_LIMIT: Duration = Duration::from_secs(5);

type Finish = Arc<dyn Fn() + 'static>;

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

fn make_finish<F>(shared: Arc<Mutex<RunState>>, on_finish: Arc<Mutex<Option<F>>>) -> Finish
where
    F: FnOnce(Outcome) -> i32 + 'static,
{
    Arc::new(move || {
        if let Some(on_finish) = on_finish.lock().expect("finish callback poisoned").take() {
            let outcome = {
                let mut state = shared.lock().expect("run state poisoned");
                state.timed_out |= state.ended.is_none();
                state.outcome()
            };
            let code = on_finish(outcome);
            let _ = std::io::Write::flush(&mut std::io::stdout());
            std::process::exit(code);
        }
    })
}

/// Runs the GUI until the measured window is over (or the watchdog fires).
pub fn run<F>(args: Args, timeline: Arc<Timeline>, on_finish: F) -> anyhow::Result<()>
where
    F: FnOnce(Outcome) -> i32 + 'static,
{
    let deadline = Instant::now() + args.hard_deadline();
    let is_offscreen = args.mode == Mode::Offscreen;
    let content = args.size;
    let shared = Arc::new(Mutex::new(RunState::new(args, timeline)));
    let on_finish: Arc<Mutex<Option<F>>> = Arc::new(Mutex::new(Some(on_finish)));
    application().run(move |cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![Menu {
            name: "spike-c-timeline".into(),
            items: vec![MenuItem::action("Quit", Quit)],
            disabled: false,
        }]);
        cx.activate(true);
        let finish = make_finish(shared.clone(), on_finish.clone());
        cx.on_app_quit({
            let finish = finish.clone();
            move |_| {
                finish();
                std::future::ready(())
            }
        })
        .detach();
        spawn_watchdog(cx, shared.clone(), deadline, finish.clone());

        let assumed_scale = if cfg!(target_os = "macos") { 2.0 } else { 1.0 };
        let width = content.0 as f32 / assumed_scale;
        let height = content.1 as f32 / assumed_scale + TITLE_BAR + STATUS_BAR;
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("editroom-rs · spike C timeline".into()),
                    ..Default::default()
                }),
                focus: true,
                ..Default::default()
            },
            {
                let shared = shared.clone();
                let finish = finish.clone();
                move |_, cx| {
                    cx.new(|_| TimelineView {
                        shared,
                        finish,
                        live: !is_offscreen,
                    })
                }
            },
        );
        if is_offscreen {
            let shared = shared.clone();
            let finish = finish.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                let handle: AnyWindowHandle = match opened.await {
                    Ok(handle) => handle.into(),
                    Err(error) => {
                        eprintln!("spike-c-timeline: cannot open the window: {error}");
                        return;
                    }
                };
                let interval = {
                    let state = shared.lock().expect("run state poisoned");
                    let pace = state.args.pace_fps;
                    (pace > 0.0).then(|| Duration::from_secs_f64(1.0 / pace))
                };
                let mut next = Instant::now();
                let mut last_done: Option<Instant> = None;
                loop {
                    if let Some(interval) = interval {
                        next += interval;
                        let sleep = next.saturating_duration_since(Instant::now());
                        cx.background_executor().timer(sleep).await;
                        let mut state = shared.lock().expect("run state poisoned");
                        if last_done.is_some_and(|done| done > next) {
                            state.missed += 1;
                        }
                        // A late tick starts a fresh grid instead of catching up.
                        if Instant::now() > next + interval / 4 {
                            state.late_ticks += 1;
                            next = Instant::now();
                        }
                    }
                    let again = cx.update_window(handle, |_, window, cx| {
                        offscreen_step(window, cx, &shared, interval.is_some(), &finish)
                    });
                    last_done = Some(Instant::now());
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

/// One offscreen step: advance the playhead, draw, optionally read back the
/// rendered image, record the frame. Returns `false` once the run is over.
fn offscreen_step(
    window: &mut Window,
    cx: &mut App,
    shared: &Arc<Mutex<RunState>>,
    paced: bool,
    finish: &Finish,
) -> bool {
    let now = Instant::now();
    {
        let mut state = shared.lock().expect("run state poisoned");
        state.advance_playhead(now);
        state.refresh_status(now);
    }
    // Nothing marks the view dirty between steps: ask for a full redraw.
    window.refresh();
    let render_started = Instant::now();
    let _ = window.draw(cx);
    let drawn = Instant::now();
    let frame_ms = millis(drawn - render_started);
    let mut render_ms = None;
    if !paced {
        let rendering = Instant::now();
        match window.render_to_image() {
            Ok(image) => {
                render_ms = Some(millis(rendering.elapsed()));
                let save = {
                    let mut state = shared.lock().expect("run state poisoned");
                    if state.should_save_png() {
                        let path = state.png_path();
                        match path {
                            Some(path) => match image.save(&path) {
                                Ok(()) => {
                                    state.mark_png_saved();
                                    None
                                }
                                Err(error) => {
                                    Some(format!("cannot save {}: {error}", path.display()))
                                }
                            },
                            None => None,
                        }
                    } else {
                        None
                    }
                };
                if let Some(message) = save {
                    eprintln!("spike-c-timeline: {message}");
                }
            }
            Err(error) => {
                eprintln!("spike-c-timeline: render_to_image failed: {error:#}");
                return false;
            }
        }
    }
    let active = window.is_window_active();
    let ended = {
        let mut state = shared.lock().expect("run state poisoned");
        state.record_offscreen(render_started, frame_ms, render_ms, active)
    };
    if ended {
        let finish = finish.clone();
        cx.defer(move |_cx| finish());
        return false;
    }
    true
}

struct TimelineView {
    shared: Arc<Mutex<RunState>>,
    finish: Finish,
    /// `live`: the display link calls us; `offscreen`: the timer loop does.
    live: bool,
}

impl Render for TimelineView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            state.advance_playhead(render_started);
            state.refresh_status(render_started);
            state.status_line.clone()
        };
        let shared = self.shared.clone();
        let finish = self.finish.clone();
        let live = self.live;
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
                            paint_timeline(&shared, bounds, window, cx);
                            if live {
                                let done = Instant::now();
                                let quit = {
                                    let mut state = shared.lock().expect("run state poisoned");
                                    state.record_live(
                                        render_started,
                                        done,
                                        window.is_window_active(),
                                    )
                                };
                                if quit {
                                    let finish = finish.clone();
                                    cx.defer(move |_cx| finish());
                                }
                            }
                        },
                    )
                    .size_full(),
                ),
            )
            .child(
                div()
                    .h(px(STATUS_BAR))
                    .flex()
                    .items_center()
                    .px_3()
                    .text_xs()
                    .bg(rgb(0x26292f))
                    .child(status),
            )
    }
}

fn qb(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds {
        origin: point(px(x), px(y)),
        size: size(px(w.max(0.0)), px(h.max(0.0))),
    }
}

pub fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn fmt_time(seconds: f64) -> String {
    let total = seconds.max(0.0);
    let minutes = (total / 60.0).floor() as i64;
    let secs = total - minutes as f64 * 60.0;
    format!("{minutes}:{secs:04.1}")
}

/// Shapes and paints one line of text at `(x, y)` (top-left, points).
#[allow(clippy::too_many_arguments)]
fn paint_label(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    mono: bool,
    color: impl Into<Hsla>,
) {
    let color: Hsla = color.into();
    let font = Font {
        family: SharedString::from(if mono { "Menlo" } else { ".SystemUIFont" }),
        ..Default::default()
    };
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    if let Ok(mut lines) = window.text_system().shape_text(
        SharedString::from(text.to_string()),
        px(font_size),
        &[run],
        None,
        None,
    ) && let Some(line) = lines.first_mut()
    {
        let _ = line.paint(
            point(px(x), px(y)),
            px(font_size * 1.2),
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

/// Paints the whole timeline canvas for one frame.
fn paint_timeline(
    shared: &Arc<Mutex<RunState>>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let (timeline, playhead, view_start, pps, scale_factor) = {
        let state = shared.lock().expect("run state poisoned");
        let timeline = Arc::clone(&state.timeline);
        let playhead = state.playhead;
        let width = (f32::from(bounds.size.width) - GUTTER).max(1.0);
        let duration = timeline.duration;
        let (view_start, pps) = match state.args.view {
            ViewMode::Full => (0.0f64, width / duration as f32),
            ViewMode::Normal => {
                let span = state.args.visible_seconds.min(duration).max(0.5);
                let start = (playhead - span * 0.35).clamp(0.0, (duration - span).max(0.0));
                (start, width / span as f32)
            }
        };
        (timeline, playhead, view_start, pps, state.scale_factor)
    };
    let mut quads = 0u32;
    let mut labels = 0u32;
    let mut clips_drawn = 0u32;

    let left = f32::from(bounds.origin.x) + GUTTER;
    let top = f32::from(bounds.origin.y);
    let width = (f32::from(bounds.size.width) - GUTTER).max(1.0);
    let height = f32::from(bounds.size.height);
    let view_end = view_start + width as f64 / pps as f64;
    let x_of = |t: f64| left + ((t - view_start) as f32) * pps;
    let lanes_top = top + RULER_H;
    let lanes_height = TRACK_H * crate::model::TRACKS as f32;
    let captions_y = lanes_top + lanes_height + 3.0;

    // Window background and the track gutter.
    window.paint_quad(gpui::fill(bounds, rgb(0x121418)));
    window.paint_quad(gpui::fill(
        qb(f32::from(bounds.origin.x), top, GUTTER, height),
        rgb(0x1a1d22),
    ));
    quads += 2;

    // Track rows and their names in the gutter.
    for track in 0..crate::model::TRACKS {
        let y = lanes_top + track as f32 * TRACK_H;
        let lane = if track % 2 == 0 { 0x1b1f26 } else { 0x181c22 };
        window.paint_quad(gpui::fill(qb(left, y, width, TRACK_H), rgb(lane)));
        window.paint_quad(gpui::fill(
            qb(left, y + TRACK_H - 1.0, width, 1.0),
            rgb(0x232830),
        ));
        quads += 2;
        let name = if track < crate::model::VIDEO_TRACKS {
            format!("V{}", track + 1)
        } else {
            format!("A{}", track - crate::model::VIDEO_TRACKS + 1)
        };
        paint_label(
            window,
            cx,
            &name,
            f32::from(bounds.origin.x) + 10.0,
            y + 8.0,
            11.0,
            true,
            rgb(0x9aa4b2),
        );
        labels += 1;
    }

    // Ruler, vertical grid and time labels.
    window.paint_quad(gpui::fill(qb(left, top, width, RULER_H), rgb(0x22262e)));
    quads += 1;
    let steps = [
        0.5f64, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0,
    ];
    let step = steps
        .iter()
        .copied()
        .find(|s| *s * pps as f64 >= 80.0)
        .unwrap_or(1200.0);
    let mut tick_time = (view_start / step).floor() * step;
    while tick_time <= view_end + step {
        let x = x_of(tick_time);
        if x >= left && x <= left + width {
            window.paint_quad(gpui::fill(
                qb(x, top + RULER_H - 7.0, 1.0, 7.0),
                rgb(0x596273),
            ));
            window.paint_quad(gpui::fill(
                qb(x, lanes_top, 1.0, lanes_height),
                rgb(0x2a3038),
            ));
            quads += 2;
            paint_label(
                window,
                cx,
                &fmt_time(tick_time),
                x + 3.0,
                top + 4.0,
                10.0,
                true,
                rgb(0xb6bdc8),
            );
            labels += 1;
        }
        tick_time += step;
    }

    // Clips: cull by the visible time range, then draw the full block: body,
    // header strip, filmstrip cells or waveform bars, and a label.
    for clip in timeline.visible_clips(view_start, view_end) {
        let x0 = x_of(clip.start).clamp(left, left + width);
        let x1 = x_of(clip.end()).clamp(left, left + width);
        let w = x1 - x0;
        if w < 1.0 {
            continue;
        }
        let y = lanes_top + clip.track as f32 * TRACK_H + 3.0;
        let h = TRACK_H - 7.0;
        let audio = clip.is_audio();
        let body = if audio { rgb(0x2b5546) } else { rgb(0x31506f) };
        let border = if audio { rgb(0x74c79a) } else { rgb(0x7fb4e6) };
        window.paint_quad(gpui::quad(
            qb(x0, y, w, h),
            Corners::from(px(5.0)),
            body,
            gpui::Edges::all(px(1.0)),
            border,
            gpui::BorderStyle::default(),
        ));
        window.paint_quad(gpui::fill(
            qb(x0 + 1.0, y + 1.0, (w - 2.0).max(0.0), 3.0),
            border.opacity(0.55),
        ));
        quads += 2;
        clips_drawn += 1;

        if audio {
            // Waveform sketch: deterministic bars from the clip id.
            let bars = ((w / 5.0).floor() as i32).clamp(1, 24) as u32;
            let bar_w = (w - 4.0) / bars as f32;
            for bar in 0..bars {
                let hash = (clip.id as u64)
                    .wrapping_mul(2_654_435_761)
                    .wrapping_add(bar as u64 * 40_503);
                let amp = 0.18 + 0.82 * ((hash >> 9) & 0xff) as f32 / 255.0;
                let bh = ((h - 14.0) * 0.42 * amp).max(1.0);
                window.paint_quad(gpui::fill(
                    qb(
                        x0 + 2.0 + bar as f32 * bar_w,
                        y + h - 3.0 - bh,
                        (bar_w - 0.6).max(0.5),
                        bh,
                    ),
                    rgb(0x86d9ac).opacity(0.8),
                ));
                quads += 1;
            }
        } else {
            // Filmstrip cells: a few tinted rectangles along the clip.
            let cells = ((w / 26.0).floor() as i32).clamp(1, 6) as u32;
            let cell_w = (w - 4.0) / cells as f32;
            for cell in 0..cells {
                let shade = if (clip.id + cell as usize).is_multiple_of(2) {
                    rgb(0x4d6e91)
                } else {
                    rgb(0x3d5a78)
                };
                window.paint_quad(gpui::fill(
                    qb(
                        x0 + 2.0 + cell as f32 * cell_w,
                        y + 6.0,
                        (cell_w - 1.0).max(0.5),
                        h * 0.45,
                    ),
                    shade,
                ));
                quads += 1;
            }
        }
        if w >= 46.0 {
            let label = format!("{} {}", if audio { "A" } else { "V" }, clip.id);
            paint_label(
                window,
                cx,
                &label,
                x0 + 4.0,
                y + 5.0,
                9.5,
                false,
                rgb(0xe8ecf2),
            );
            labels += 1;
        }
    }

    // Captions lane under the tracks.
    window.paint_quad(gpui::fill(
        qb(left, captions_y, width, CAPTION_H),
        rgb(0x1d1a26),
    ));
    quads += 1;
    for caption in &timeline.captions {
        if caption.end < view_start || caption.start > view_end {
            continue;
        }
        let x0 = x_of(caption.start).clamp(left, left + width);
        let x1 = x_of(caption.end).clamp(left, left + width);
        let w = x1 - x0;
        if w < 2.0 {
            continue;
        }
        window.paint_quad(gpui::quad(
            qb(x0, captions_y + 2.0, w, CAPTION_H - 4.0),
            Corners::from(px(3.0)),
            rgb(0x463b68),
            gpui::Edges::all(px(1.0)),
            rgb(0x8f7fd6),
            gpui::BorderStyle::default(),
        ));
        quads += 1;
        if w >= 44.0 {
            paint_label(
                window,
                cx,
                &caption.text,
                x0 + 4.0,
                captions_y + 4.0,
                9.0,
                false,
                rgb(0xded8f5),
            );
            labels += 1;
        }
    }

    // Markers: a vertical line through every lane plus a flag and a label.
    for marker in &timeline.markers {
        if marker.time < view_start || marker.time > view_end {
            continue;
        }
        let x = x_of(marker.time);
        window.paint_quad(gpui::fill(
            qb(x, top + RULER_H, 1.5, lanes_height),
            rgb(0xe0b64c).opacity(0.85),
        ));
        window.paint_quad(gpui::fill(qb(x, top + RULER_H, 20.0, 11.0), rgb(0xb98f2d)));
        paint_label(
            window,
            cx,
            &marker.label,
            x + 2.0,
            top + RULER_H + 1.0,
            8.5,
            true,
            rgb(0x1b1b1b),
        );
        quads += 2;
        labels += 1;
    }

    // The playhead being dragged: stem, handle and a time label.
    let playhead_x = x_of(playhead);
    if playhead_x >= left - 8.0 && playhead_x <= left + width + 8.0 {
        let x = playhead_x.clamp(left, left + width);
        window.paint_quad(gpui::fill(
            qb(x - 1.0, top, 2.0, lanes_top + lanes_height - top),
            rgb(0xff5a5f),
        ));
        window.paint_quad(gpui::quad(
            qb(x - 6.0, top, 12.0, 9.0),
            Corners::from(px(2.0)),
            rgb(0xff5a5f),
            gpui::Edges::default(),
            gpui::transparent_black(),
            gpui::BorderStyle::default(),
        ));
        let label = format!("{:.1}s", playhead);
        paint_label(
            window,
            cx,
            &label,
            (x + 9.0).min(left + width - 40.0),
            top + 2.0,
            9.5,
            true,
            rgb(0xffd0d2),
        );
        quads += 2;
        labels += 1;
    }

    {
        let mut state = shared.lock().expect("run state poisoned");
        state.paints += 1;
        state.canvas_px = (
            (f32::from(bounds.size.width) * scale_factor).round() as u32,
            (f32::from(bounds.size.height) * scale_factor).round() as u32,
        );
        state.drawn_clips = clips_drawn;
        state.drawn_quads = quads;
        state.drawn_labels = labels;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_labels_are_minutes_and_tenths() {
        assert_eq!(fmt_time(0.0), "0:00.0");
        assert_eq!(fmt_time(65.4), "1:05.4");
        assert_eq!(fmt_time(-1.0), "0:00.0");
    }
}

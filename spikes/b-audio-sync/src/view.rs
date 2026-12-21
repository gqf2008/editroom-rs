//! GPUI side of the spike: a one-second ruler with a playhead that follows the
//! audio clock, plus the per-frame bookkeeping the sync numbers come from.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Context, Menu, MenuItem, Pixels,
    Render, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, canvas, div, fill,
    point, prelude::*, px, rgb, size,
};
use gpui_platform::application;

use crate::args::{Args, Mode};
use crate::audio::{Clock, DeviceInfo, Latency};
use crate::lead::{LeadEstimator, LeadSource};
use crate::stats::Samples;

actions!(spike, [Quit]);

const RULER_HEIGHT: f32 = 160.0;
/// The beep burst is 40 ms long: it fills this share of a one-second ruler.
const BEEP_SHARE: f32 = 0.04;

/// One produced frame.
#[derive(Clone, Copy)]
pub struct Frame {
    /// Timeline time (seconds) the playhead showed.
    pub t_vis: f64,
    /// Audio timeline position (seconds) heard at `t_ready`, read right then:
    /// the clock can only be evaluated for "now" and later.
    pub t_heard: f64,
}

/// The UI side of a finished run.
pub struct Outcome {
    pub frames: Vec<Frame>,
    pub measured_s: f64,
    pub draw_ms: Samples,
    pub render_ms: Samples,
    pub interval_ms: Samples,
    /// Live mode: how far ahead of "now" the playhead was drawn (median of
    /// the leads used in the measured window).
    pub live_lead_ms: Option<f64>,
    /// Live mode: where that lead came from (`--lead-ms`, measured refresh
    /// interval, or the fallback before enough frames were seen).
    pub live_lead_source: Option<LeadSource>,
    pub never_painted: bool,
    pub timed_out: bool,
}

struct RunState {
    args: Args,
    clock: Arc<Clock>,
    /// Timeline time currently on the playhead.
    shown: f64,
    first_frame: Option<Instant>,
    measure_from: Option<Instant>,
    ended: Option<Instant>,
    previous: Option<Instant>,
    /// When the last frame was produced, measured window or not.
    last_frame: Option<Instant>,
    frames: Vec<Frame>,
    draw_ms: Samples,
    render_ms: Samples,
    interval_ms: Samples,
    /// Smoothed render time; timer mode aims the playhead this far ahead.
    render_ema_ms: f64,
    /// Live mode lead: half the measured frame interval unless `--lead-ms`.
    lead: LeadEstimator,
    /// Live mode: the lead each measured frame was drawn with (ms) and
    /// where it came from at that moment.
    live_lead_used: Vec<(f64, LeadSource)>,
    png: Option<PathBuf>,
    png_saved: bool,
    timed_out: bool,
    caption: String,
    readout: String,
    readout_at: Option<Instant>,
}

/// Reports the run once, then ends the process with the exit code `on_finish`
/// returns: quitting a GPUI app terminates the process inside its run loop.
type Finish = Arc<dyn Fn() + 'static>;

/// Opens the window and runs until the measured window is over.
///
/// `on_finish` runs exactly once, on the main thread, before the process ends.
pub fn run<F>(
    args: Args,
    device: &DeviceInfo,
    latency: Option<Latency>,
    clock: Arc<Clock>,
    on_finish: F,
) -> anyhow::Result<()>
where
    F: FnOnce(Outcome) -> i32 + 'static,
{
    let is_live = args.mode == Mode::Live;
    // Aim at the middle of the frame's time on screen: half a refresh ahead.
    // `--lead-ms` fixes it; otherwise the run measures its own frame interval
    // (falling back to half a 120 Hz frame until there are samples).
    let lead = LeadEstimator::new(args.lead_ms);
    let deadline = Instant::now() + args.hard_deadline();
    let interval = Duration::from_secs_f64(args.interval_ms / 1000.0);
    let png = args.png.clone();
    let caption = format!(
        "{} · {} Hz · {} ch · {}",
        device.name,
        device.rate,
        device.channels,
        describe_latency(latency)
    );
    let shared = Arc::new(Mutex::new(RunState {
        lead,
        live_lead_used: Vec::new(),
        args,
        clock,
        shown: 0.0,
        first_frame: None,
        measure_from: None,
        ended: None,
        previous: None,
        last_frame: None,
        frames: Vec::new(),
        draw_ms: Samples::default(),
        render_ms: Samples::default(),
        interval_ms: Samples::default(),
        render_ema_ms: 0.0,
        png,
        png_saved: false,
        timed_out: false,
        caption,
        readout: String::new(),
        readout_at: None,
    }));
    let on_finish: Arc<Mutex<Option<F>>> = Arc::new(Mutex::new(Some(on_finish)));
    application().run(move |cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![Menu {
            name: "spike-b-audio".into(),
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

        let bounds = Bounds::centered(None, size(px(900.0), px(420.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("editroom-rs · spike B".into()),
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
                        live: is_live,
                    })
                }
            },
        );
        if is_live {
            opened.detach_and_log_err(cx);
            return;
        }
        // Timer mode: the display link is paused (locked session), so frames
        // are produced here, one per tick.
        let shared = shared.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            let handle: AnyWindowHandle = match opened.await {
                Ok(handle) => handle.into(),
                Err(error) => {
                    eprintln!("spike-b-audio: cannot open the window: {error}");
                    return;
                }
            };
            let mut next = Instant::now();
            loop {
                next += interval;
                let sleep = next.saturating_duration_since(Instant::now());
                cx.background_executor().timer(sleep).await;
                let again =
                    cx.update_window(handle, |_, window, cx| timer_step(window, cx, &shared));
                // `Ok(false)`: the measured window is over; `Err`: no window left.
                if !matches!(again, Ok(true)) {
                    finish();
                    return;
                }
                // Fell behind the grid: do not try to catch up.
                if Instant::now() > next + interval {
                    next = Instant::now();
                }
            }
        })
        .detach();
    });
    // Reached only on platforms whose run loop hands control back on quit.
    Ok(())
}

struct SpikeView {
    shared: Arc<Mutex<RunState>>,
    finish: Finish,
    live: bool,
}

impl Render for SpikeView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // Live mode: keep the display link running, one paint per refresh.
        if self.live {
            window.request_animation_frame();
        }
        let now = Instant::now();
        let (fraction, readout, shown) = {
            let mut state = self.shared.lock().expect("run state poisoned");
            // What will be heard in the middle of this frame's time on screen.
            state.shown = state.clock.heard_seconds(now + state.lead.lead());
            (
                fraction(state.shown),
                state.refresh_readout(now),
                state.shown,
            )
        };
        let paint_shared = self.live.then(|| self.shared.clone());
        let finish = self.finish.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .bg(rgb(0x1b1d21))
            .text_color(rgb(0xe8e9ec))
            .font_family("Helvetica")
            .child(
                div().h(px(RULER_HEIGHT)).w_full().child(
                    canvas(
                        move |bounds, _, _| bounds,
                        move |bounds, _, window, cx| {
                            paint_ruler(bounds, window, fraction);
                            // Live mode: the paint itself is the record.
                            if let Some(shared) = &paint_shared
                                && let Some(over) = live_record(shared, shown)
                                && over
                            {
                                let finish = finish.clone();
                                cx.defer(move |_cx| finish());
                            }
                        },
                    )
                    .size_full(),
                ),
            )
            .child(div().text_3xl().child(format!("{shown:8.3} s")))
            .child(div().text_sm().text_color(rgb(0xaeb3bc)).child(readout))
    }
}

/// Where the playhead stands inside the current second (0..1).
fn fraction(shown: f64) -> f32 {
    shown.rem_euclid(1.0) as f32
}

/// The lead to report for a live run: the median of the per-frame leads used
/// in the measured window (the same rank `Summary::of(...).p50` picks) and
/// the source of that median frame. `None` when no frame was measured.
fn summarize_lead_used(used: &[(f64, LeadSource)]) -> Option<(f64, LeadSource)> {
    if used.is_empty() {
        return None;
    }
    let mut sorted = used.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let index = ((sorted.len() as f64 - 1.0) * 0.5)
        .round()
        .clamp(0.0, (sorted.len() - 1) as f64) as usize;
    Some(sorted[index])
}

/// One second of timeline: ten ticks, the beep window, and the playhead.
fn paint_ruler(bounds: Bounds<Pixels>, window: &mut Window, fraction: f32) {
    let width = f32::from(bounds.size.width);
    let x_at = |part: f32| bounds.origin.x + px(width * part);
    let bar = |x: Pixels, bar_width: f32, color: gpui::Rgba| {
        fill(
            Bounds {
                origin: point(x, bounds.origin.y),
                size: size(px(bar_width), bounds.size.height),
            },
            color,
        )
    };
    window.paint_quad(bar(bounds.origin.x, width, rgb(0x101214)));
    window.paint_quad(bar(x_at(0.0), width * BEEP_SHARE, rgb(0x24407a)));
    for tick in 0..=10 {
        let part = f32::from(u16::try_from(tick).unwrap_or(0)) / 10.0;
        let tick_width = if tick % 5 == 0 { 2.0 } else { 1.0 };
        window.paint_quad(bar(
            x_at(part) - px(tick_width / 2.0),
            tick_width,
            rgb(0x4a4f58),
        ));
    }
    let playhead = (x_at(fraction) - px(1.5)).max(bounds.origin.x);
    window.paint_quad(bar(playhead, 3.0, rgb(0xff5a3c)));
}

/// Live mode: one record per painted frame. `Some(true)` once the run is over.
fn live_record(shared: &Arc<Mutex<RunState>>, shown: f64) -> Option<bool> {
    let mut state = shared.lock().expect("run state poisoned");
    let ready = Instant::now();
    let heard = state.clock.heard_seconds(ready);
    state.count(shown, ready, heard);
    state.ended.map(|_| true)
}

/// Timer mode: draw, render, record. Returns `false` once the run is over.
fn timer_step(window: &mut Window, cx: &mut App, shared: &Arc<Mutex<RunState>>) -> bool {
    let started = Instant::now();
    let mut state = shared.lock().expect("run state poisoned");
    // The frame is on screen once it is rendered: aim that far ahead.
    let aim = started + Duration::from_secs_f64(state.render_ema_ms / 1000.0);
    state.shown = state.clock.heard_seconds(aim);
    let shown = state.shown;
    drop(state);

    // Nothing marks the view dirty between ticks, so ask for a full redraw;
    // otherwise GPUI reuses the previous frame's paint.
    window.refresh();
    let _ = window.draw(cx);
    let drawn = Instant::now();
    let rendered = window.render_to_image();
    let ready = Instant::now();
    let render_ms = (ready - drawn).as_secs_f64() * 1000.0;

    let mut state = shared.lock().expect("run state poisoned");
    state.render_ema_ms = if state.render_ema_ms == 0.0 {
        render_ms
    } else {
        0.9 * state.render_ema_ms + 0.1 * render_ms
    };
    match rendered {
        Ok(image) => {
            // Keep a frame from the middle of the run, once the ruler is laid out.
            if state.frames.len() == 120
                && let Some(path) = state.png.clone()
            {
                match image.save(&path) {
                    Ok(()) => {
                        state.png_saved = true;
                        eprintln!(
                            "spike-b-audio: saved {} at playhead {:.3} s",
                            path.display(),
                            shown
                        );
                    }
                    Err(error) => {
                        eprintln!("spike-b-audio: cannot save {}: {error}", path.display())
                    }
                }
            }
        }
        Err(error) => {
            eprintln!("spike-b-audio: render_to_image failed: {error:#}");
            return false;
        }
    }
    let heard = state.clock.heard_seconds(ready);
    state.draw_ms.push((drawn - started).as_secs_f64() * 1000.0);
    state.render_ms.push(render_ms);
    state.count(shown, ready, heard);
    state.ended.is_none()
}

impl RunState {
    /// Counts a produced frame once the measurement window has begun.
    fn count(&mut self, shown: f64, ready: Instant, heard: f64) {
        self.last_frame = Some(ready);
        let (from, until) = self.measurement_window(ready);
        if ready >= until {
            self.ended.get_or_insert(until);
            return;
        }
        // The lead this frame was drawn with, before the interval below can
        // update it for the next frame; its source is recorded with it so a
        // short window cannot report a lead and a source from different frames.
        let lead_used = (self.lead.lead_ms(), self.lead.source());
        if let Some(previous) = self.previous.replace(ready) {
            let interval_ms = (ready - previous).as_secs_f64() * 1000.0;
            self.interval_ms.push(interval_ms);
            self.lead.observe(interval_ms);
        }
        if ready < from {
            return;
        }
        self.measure_from.get_or_insert(from);
        if self.args.mode == Mode::Live {
            self.live_lead_used.push(lead_used);
        }
        self.frames.push(Frame {
            t_vis: shown,
            t_heard: heard,
        });
    }

    /// The window runs from `warmup` after the first frame for `seconds`.
    fn measurement_window(&mut self, now: Instant) -> (Instant, Instant) {
        let first = *self.first_frame.get_or_insert(now);
        let from = first + Duration::from_secs_f64(self.args.warmup);
        (from, from + Duration::from_secs_f64(self.args.seconds))
    }

    fn refresh_readout(&mut self, now: Instant) -> String {
        if self
            .readout_at
            .is_some_and(|at| now - at < Duration::from_millis(250))
        {
            return self.readout.clone();
        }
        self.readout_at = Some(now);
        let measured = self.measure_from.map_or(0.0, |from| {
            now.saturating_duration_since(from).as_secs_f64()
        });
        let lead = match self.args.mode {
            Mode::Live => format!(
                " · lead {:.2} ms ({})",
                self.lead.lead_ms(),
                self.lead.source().name()
            ),
            Mode::Timer => String::new(),
        };
        self.readout = format!(
            "{} · {} mode · {} frames in {:.1} s · {:.1} fps · draw {:.2} ms · render {:.2} ms{}",
            self.caption,
            self.args.mode.name(),
            self.frames.len(),
            measured,
            if measured > 0.0 {
                self.frames.len() as f64 / measured
            } else {
                0.0
            },
            self.draw_ms.summary().p50,
            self.render_ms.summary().p50,
            lead,
        );
        self.readout.clone()
    }

    fn outcome(&self) -> Outcome {
        let live = self.args.mode == Mode::Live;
        // The lead actually used in the measured window and the source of
        // that median frame; before any measured frame, the estimator's
        // current lead and source stand in for the report.
        let mut live_lead_ms = None;
        let mut live_lead_source = None;
        if live {
            let (lead_ms, source) = summarize_lead_used(&self.live_lead_used)
                .unwrap_or((self.lead.lead_ms(), self.lead.source()));
            live_lead_ms = Some(lead_ms);
            live_lead_source = Some(source);
        }
        Outcome {
            frames: self.frames.clone(),
            measured_s: self
                .ended
                .zip(self.measure_from)
                .map_or(0.0, |(end, from)| end.duration_since(from).as_secs_f64()),
            draw_ms: self.draw_ms.clone(),
            render_ms: self.render_ms.clone(),
            interval_ms: self.interval_ms.clone(),
            live_lead_ms,
            live_lead_source,
            never_painted: self.first_frame.is_none(),
            timed_out: self.timed_out,
        }
    }
}

fn describe_latency(latency: Option<Latency>) -> String {
    latency.map_or_else(
        || "latency unknown".to_string(),
        |latency| {
            format!(
                "latency {} frames (buffer {} + device {} + safety {})",
                latency.total_frames(),
                latency.buffer_frames,
                latency.device_frames,
                latency.safety_frames
            )
        },
    )
}

/// Calls `on_finish` once with the UI side of the run, then ends the process
/// with its exit code.
fn make_finish<F>(shared: Arc<Mutex<RunState>>, on_finish: Arc<Mutex<Option<F>>>) -> Finish
where
    F: FnOnce(Outcome) -> i32 + 'static,
{
    Arc::new(move || {
        // The last frame and the watchdog may both ask; only the first reports.
        if let Some(on_finish) = on_finish.lock().expect("finish callback poisoned").take() {
            let outcome = {
                let mut state = shared.lock().expect("run state poisoned");
                state.timed_out |= state.ended.is_none();
                state.outcome()
            };
            let code = on_finish(outcome);
            let _ = std::io::stdout().flush();
            std::process::exit(code);
        }
    })
}

/// A live window that produces no frame for this long is not being refreshed.
const STALL_LIMIT: Duration = Duration::from_secs(5);

/// Watchdog so a window that stops being refreshed ends the run instead of
/// hanging. Under a locked session or a sleeping display the window is
/// occluded, GPUI pauses its display link and no frame ever arrives.
///
/// It runs as a foreground task: the app handle is not `Send`.
fn spawn_watchdog(cx: &mut App, shared: Arc<Mutex<RunState>>, deadline: Instant, finish: Finish) {
    let first_seen = Instant::now();
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let (last_frame, over) = {
                let state = shared.lock().expect("run state poisoned");
                (state.last_frame, state.ended.is_some())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Summary;

    #[test]
    fn short_live_window_reports_the_source_of_the_median_lead() {
        // Two frames drawn with the fallback and one with the measured
        // lead: the median lead is the fallback, so its source must be the
        // fallback too — not the estimator's final (measured) state.
        let used = [
            (4.1667, LeadSource::Fallback),
            (4.1667, LeadSource::Fallback),
            (8.3333, LeadSource::Measured),
        ];
        let (lead, source) = summarize_lead_used(&used).expect("frames");
        assert!((lead - 4.1667).abs() < 1e-9, "{lead}");
        assert_eq!(source, LeadSource::Fallback);
        assert_eq!(
            lead,
            Summary::of(&[4.1667, 4.1667, 8.3333]).p50,
            "the reported lead is the same median the summary reports"
        );
    }

    #[test]
    fn median_lead_source_follows_the_majority_median_frames() {
        let mut used = vec![(8.3333, LeadSource::Measured); 5];
        used.extend([(4.1667, LeadSource::Fallback); 2]);
        let (lead, source) = summarize_lead_used(&used).expect("frames");
        assert!((lead - 8.3333).abs() < 1e-9, "{lead}");
        assert_eq!(source, LeadSource::Measured);

        // A flag run reports the flag source and value.
        let flagged = vec![(4.167, LeadSource::Flag); 3];
        assert_eq!(
            summarize_lead_used(&flagged),
            Some((4.167, LeadSource::Flag))
        );
        assert_eq!(summarize_lead_used(&[]), None);
    }
}

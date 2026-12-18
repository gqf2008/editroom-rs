//! Player benchmark: plays a timeline the way the UI will (60 Hz poll of
//! `frame()`/`position()`/`stats()`), then prints one JSON line with the
//! evidence numbers.
//!
//! ```text
//! cargo run -p editroom-media --release -j 4 --example player_bench -- \
//!     <clip> [--backend software|videotoolbox] [--seconds 30] \
//!     [--timeline a.mp4,b.mp4,c.mp4] [--seek-bench]
//! ```
//!
//! Always runs with `silent: true` (unattended session): the audio
//! pipeline and the master clock are real, the device gets zeros.
//! Diagnostics go to stderr; stdout carries only the JSON line.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use editroom_media::{
    ClipMedia, Player, PlayerOptions, Timeline, TimelineClip, VideoBackend, probe,
};

struct Args {
    clip: PathBuf,
    backend: VideoBackend,
    seconds: f64,
    timeline: Vec<PathBuf>,
    seek_bench: bool,
}

fn parse_args() -> Option<Args> {
    let mut args = std::env::args().skip(1);
    let clip = PathBuf::from(args.next()?);
    let mut parsed = Args {
        clip,
        backend: VideoBackend::Software,
        seconds: 30.0,
        timeline: Vec::new(),
        seek_bench: false,
    };
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--backend" => {
                parsed.backend = match args.next()?.as_str() {
                    "software" => VideoBackend::Software,
                    "videotoolbox" => VideoBackend::VideoToolbox,
                    other => {
                        eprintln!("unknown --backend {other}");
                        return None;
                    }
                };
            }
            "--seconds" => {
                parsed.seconds = args.next()?.parse().ok()?;
            }
            "--timeline" => {
                let list = args.next()?;
                parsed.timeline = list.split(',').map(PathBuf::from).collect();
            }
            "--seek-bench" => parsed.seek_bench = true,
            other => {
                eprintln!("unknown flag {other}");
                return None;
            }
        }
    }
    Some(parsed)
}

fn video_clip(path: &Path, start: f64, duration: f64) -> TimelineClip {
    TimelineClip {
        id: format!("v-{}", path.display()),
        kind: ClipMedia::Video,
        path: path.to_path_buf(),
        start: Duration::from_secs_f64(start),
        duration: Duration::from_secs_f64(duration),
        source_start: Duration::ZERO,
        speed: 1.0,
        gain: 1.0,
        audible: false,
    }
}

fn audio_clip(path: &Path, start: f64, duration: f64) -> TimelineClip {
    TimelineClip {
        id: format!("a-{}", path.display()),
        kind: ClipMedia::Audio,
        path: path.to_path_buf(),
        start: Duration::from_secs_f64(start),
        duration: Duration::from_secs_f64(duration),
        source_start: Duration::ZERO,
        speed: 1.0,
        gain: 1.0,
        audible: true,
    }
}

fn json_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn cpu_seconds() -> f64 {
    use std::ffi::c_double;
    #[repr(C)]
    struct Timeval {
        secs: i64,
        usecs: i64,
    }
    #[repr(C)]
    struct Rusage {
        ru_utime: Timeval,
        ru_stime: Timeval,
        _rest: [u64; 14],
    }
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
    let mut usage = Rusage {
        ru_utime: Timeval { secs: 0, usecs: 0 },
        ru_stime: Timeval { secs: 0, usecs: 0 },
        _rest: [0; 14],
    };
    // SAFETY: `usage` is a writable Rusage the call fills in; RUSAGE_SELF = 0.
    unsafe {
        getrusage(0, &mut usage);
    }
    (usage.ru_utime.secs + usage.ru_stime.secs) as c_double
        + (usage.ru_utime.usecs + usage.ru_stime.usecs) as c_double / 1e6
}

fn main() {
    let Some(args) = parse_args() else {
        eprintln!(
            "usage: player_bench <clip> [--backend software|videotoolbox] [--seconds 30] [--timeline a,b,c] [--seek-bench]"
        );
        std::process::exit(2);
    };

    // The timeline: a single clip, or the given sequence as consecutive
    // segments (audio clips follow their video counterparts when the file
    // carries an audio stream).
    let mut timeline = Timeline {
        fps: 30.0,
        video: Vec::new(),
        audio: Vec::new(),
    };
    let mut segments: Vec<(PathBuf, f64)> = Vec::new();
    let list: Vec<PathBuf> = if args.timeline.is_empty() {
        vec![args.clip.clone()]
    } else {
        args.timeline.clone()
    };
    let mut cursor = 0.0_f64;
    for path in &list {
        let info = match probe(path) {
            Ok(info) => info,
            Err(error) => {
                eprintln!("probe of {} failed: {error}", path.display());
                std::process::exit(1);
            }
        };
        let duration = info.duration.as_secs_f64();
        timeline.video.push(video_clip(path, cursor, duration));
        if info.audio.is_some() {
            timeline.audio.push(audio_clip(path, cursor, duration));
        }
        segments.push((path.clone(), cursor));
        cursor += duration;
    }
    let total = cursor;

    let player = Player::open(
        &timeline,
        PlayerOptions {
            backend: args.backend,
            silent: true,
            lead: Duration::from_millis(250),
        },
    )
    .expect("player");

    if args.seek_bench {
        run_seek_bench(&player, &segments, total);
        return;
    }

    // Play like the UI does: a 60 Hz timer, each tick reading the frame,
    // the position and the stats.
    let started = Instant::now();
    let cpu_before = cpu_seconds();
    player.play().expect("play");
    let mut tick = Instant::now();
    let mut last_shown = 0u64;
    let mut second_start = Instant::now();
    let mut per_second: Vec<u64> = Vec::new();
    while started.elapsed().as_secs_f64() < args.seconds {
        tick += Duration::from_millis(1000 / 60);
        let _frame = player.frame();
        let _position = player.position();
        if second_start.elapsed() >= Duration::from_secs(1) {
            let shown = player.stats().frames_shown;
            per_second.push(shown - last_shown);
            last_shown = shown;
            second_start += Duration::from_secs(1);
        }
        let now = Instant::now();
        if now < tick {
            std::thread::sleep(tick - now);
        } else {
            tick = now;
        }
    }
    let stats = player.stats();
    let wall = started.elapsed().as_secs_f64();
    let cpu = (cpu_seconds() - cpu_before) / wall * 100.0;
    let fps_avg = stats.frames_shown as f64 / wall;
    let fps_min = per_second.iter().min().copied().unwrap_or(0);

    let mut fields = vec![
        format!(
            r#""source": "{}""#,
            json_escape(&args.clip.display().to_string())
        ),
        format!(r#""backend_requested": "{}""#, backend_name(args.backend)),
        format!(r#""backend_actual": "{}""#, backend_name(player.backend())),
        format!(
            r#""fallback_reason": {}"#,
            match player.fallback_reason() {
                Some(reason) => format!(r#""{}""#, json_escape(&reason)),
                None => "null".to_owned(),
            }
        ),
        format!(r#""duration_s": {total:.3}"#),
        format!(r#""seconds": {wall:.2}"#),
        format!(r#""frames_decoded": {}"#, stats.frames_decoded),
        format!(r#""frames_shown": {}"#, stats.frames_shown),
        format!(r#""shown_fps_avg": {fps_avg:.2}"#),
        format!(r#""shown_fps_min_second": {fps_min}"#),
        format!(r#""frames_late": {}"#, stats.frames_late),
        format!(r#""audio_underruns": {}"#, stats.audio_underruns),
        format!(
            r#""lateness_p50_ms": {:.2}"#,
            stats.lateness_p50.as_secs_f64() * 1000.0
        ),
        format!(
            r#""lateness_p95_ms": {:.2}"#,
            stats.lateness_p95.as_secs_f64() * 1000.0
        ),
        format!(
            r#""lateness_max_ms": {:.2}"#,
            stats.lateness_max.as_secs_f64() * 1000.0
        ),
        format!(r#""lateness_samples": {}"#, stats.lateness_samples),
        format!(r#""unsupported_clips": {}"#, stats.unsupported_clips),
        format!(r#""cpu_percent": {cpu:.1}"#),
    ];
    if !per_second.is_empty() {
        let per_second_list = per_second
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        fields.push(format!(r#""per_second_shown": [{per_second_list}]"#));
    }
    println!("{{{}}}", fields.join(", "));
    player.shutdown();
}

fn backend_name(backend: VideoBackend) -> &'static str {
    match backend {
        VideoBackend::Software => "software",
        VideoBackend::VideoToolbox => "videotoolbox",
    }
}

/// Plays 2 s from zero, then seeks into the middle of the second segment
/// 20 times, measuring how long the new frame takes to appear.
fn run_seek_bench(player: &Player, segments: &[(PathBuf, f64)], total: f64) {
    if segments.len() < 2 {
        eprintln!("seek bench needs --timeline with at least two clips");
        std::process::exit(2);
    }
    let second_start = segments[1].1;
    let second_duration = segments
        .get(2)
        .map_or(total, |(_, start)| start - second_start);
    let target_base = second_start + second_duration / 2.0;

    player.play().expect("play");
    std::thread::sleep(Duration::from_secs_f64(2.0));

    let mut samples: Vec<f64> = Vec::new();
    for iteration in 0..20u32 {
        // Deterministic wiggle so each seek lands on a different frame.
        let wiggle = ((iteration % 5) as f64 - 2.0) * 0.2;
        let target = (target_base + wiggle).max(0.0);
        let revision_before = player.frame_revision();
        let started = Instant::now();
        player.seek(Duration::from_secs_f64(target));
        let arrived = loop {
            if player.frame_revision() > revision_before && player.frame().is_some() {
                // A new frame covering the new position has been published.
                break started.elapsed();
            }
            if started.elapsed() > Duration::from_secs(2) {
                break started.elapsed();
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        samples.push(arrived.as_secs_f64() * 1000.0);
        std::thread::sleep(Duration::from_millis(150));
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let p50 = samples[samples.len() / 2];
    let p95 = samples[((samples.len() as f64 * 0.95) as usize).min(samples.len()) - 1];
    let stats = player.stats();
    println!(
        r#"{{"mode": "seek", "backend_requested": "{}", "backend_actual": "{}", "fallback_reason": {}, "iterations": {}, "seek_p50_ms": {p50:.1}, "seek_p95_ms": {p95:.1}, "frames_shown": {}, "frames_late": {}, "audio_underruns": {}}}"#,
        backend_name(player.backend()),
        backend_name(player.backend()),
        match player.fallback_reason() {
            Some(reason) => format!(r#""{}""#, json_escape(&reason)),
            None => "null".to_owned(),
        },
        samples.len(),
        stats.frames_shown,
        stats.frames_late,
        stats.audio_underruns,
    );
    player.shutdown();
}

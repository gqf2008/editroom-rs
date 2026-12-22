//! The frame-pool allocation tests: steady playback must not allocate frame
//! buffers per frame (issue 6, `docs/ARCHITECTURE.md` §4.3 item 4), and
//! seeking into a long GOP must recycle the skipped frames instead of
//! allocating a fresh buffer for each one (P2-1, `docs/REVIEW-P4.md`).
//!
//! Both tests assert on a process-wide "Rust heap allocations >= 1 MiB"
//! counter kept by a counting `#[global_allocator]`, which cannot tell
//! threads apart. They therefore live in their own integration binary (the
//! same layout as `editroom-export`'s `tests/streaming_audio_memory.rs`):
//! inside `editroom-media`'s unit-test binary the other unit tests run in
//! parallel and any of them allocating >= 1 MiB — or the two allocation
//! tests overlapping each other — polluted the count (issue 42). A mutex
//! serialises the two tests here; nothing else runs in this process.
//!
//! IMPORTANT: any test added to this file that reads or asserts on
//! `BIG_ALLOCATIONS` MUST take the same [`allocation_lock`] for its whole
//! run — the counter is process-wide and `cargo test` runs the tests of this
//! binary in parallel, so a third test without the lock would reintroduce
//! the shared-count flake (issue 42). Tests that do not touch the counter
//! must not run alongside the existing ones either; put them in another
//! file.
//!
//! Run alone with `cargo test -p editroom-media --test pool_allocations`.
//! Skips (with the reason printed) when there is no ffmpeg or no target
//! directory to build the fixture under.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use common::extra_clip;
use editroom_media::{ClipMedia, Player, PlayerOptions, Timeline, TimelineClip, VideoBackend};

/// Counts Rust heap allocations of a frame's size or larger (the C side —
/// libavcodec, swscale — allocates through malloc and is not seen; the
/// frame buffers the player hands around are all `Vec<u8>`).
const BIG: usize = 1 << 20;
static BIG_ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

struct Counting;

fn note(size: usize) {
    if size >= BIG {
        BIG_ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Serialises the two tests: they share one process-wide counter and by
/// default `cargo test` runs the tests of a binary in parallel. A poisoned
/// lock is taken through too, so one failing assertion does not cascade
/// into the other test.
///
/// Every test in this file that touches `BIG_ALLOCATIONS` must hold this
/// lock (see the module docs): a new test that forgot it would race the
/// counter with whichever test holds the lock and make the counts flaky
/// again (issue 42 / issue 44 item 7).
fn allocation_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A 1280x720@30 H.264 clip with 440 Hz audio (a 720p BGRA frame is
/// 3.5 MiB, well over the 1 MiB threshold) under the shared test media
/// directory (`CARGO_TARGET_DIR` / `CARGO_TARGET_TMPDIR`, never /tmp or
/// $HOME; `common::extra_clip` publishes it with one rename so a concurrent
/// reader never sees a half-written file). `gop` is the keyframe interval:
/// 60 for the steady-playback clip, 300 for the long-GOP seek clip (one
/// keyframe in five seconds).
fn clip_with_gop(name: &str, gop: &str, seconds: u32) -> Option<PathBuf> {
    extra_clip(name, |ffmpeg, out| {
        Command::new(ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg(format!("testsrc=size=1280x720:rate=30:duration={seconds}"))
            .args(["-f", "lavfi", "-i"])
            .arg(format!(
                "sine=frequency=440:sample_rate=48000:duration={seconds}"
            ))
            .args([
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-g",
                gop,
                "-keyint_min",
                gop,
                "-sc_threshold",
                "0",
                "-c:a",
                "aac",
                "-b:a",
                "64k",
                "-shortest",
            ])
            .arg(out)
            .status()
            .is_ok_and(|status| status.success())
    })
}

/// The two-clip timeline both allocation tests play (the same 1280x720
/// source as one video and one audio clip, `seconds` long).
fn timeline_for(kind_name: &str, clip_path: &Path, seconds: u64) -> Timeline {
    let clip = |kind: ClipMedia| TimelineClip {
        id: format!("{kind:?}-{kind_name}"),
        kind,
        path: clip_path.to_path_buf(),
        start: Duration::ZERO,
        duration: Duration::from_secs(seconds),
        source_start: Duration::ZERO,
        speed: 1.0,
        gain: 1.0,
        audible: kind == ClipMedia::Audio,
    };
    let mut timeline = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    timeline.video.push(clip(ClipMedia::Video));
    timeline.audio.push(clip(ClipMedia::Audio));
    timeline
}

fn silent_options() -> PlayerOptions {
    PlayerOptions {
        backend: VideoBackend::Software,
        silent: true,
        ..Default::default()
    }
}

/// Steady playback must not allocate frame buffers per frame (issue 6,
/// `docs/ARCHITECTURE.md` §4.3 item 4): after a warm-up that fills the
/// decode-ahead queue, the published slot and the retired list, every
/// buffer handed to the decoder is one the pool got back. One second of
/// 30 fps playback may therefore contain no allocation of a frame's size
/// (3.5 MiB for the 1280x720 clip) or larger.
#[test]
fn steady_playback_allocates_no_frame_buffers() {
    let _guard = allocation_lock();

    let Some(clip_path) = clip_with_gop("pool-steady-720p30.mp4", "60", 8) else {
        return;
    };
    let timeline = timeline_for("steady", &clip_path, 8);
    let player = Player::open(&timeline, silent_options()).expect("player");
    player.play().expect("play");
    // Warm-up: the frames of the lead, the published slot and the retired
    // list are fresh buffers by construction.
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let warm_up = BIG_ALLOCATIONS.load(Ordering::Relaxed);
    assert!(
        warm_up >= 1,
        "the counter must see the frame buffers of the warm-up"
    );
    let shown_before = player.stats().frames_shown;
    let window = Instant::now();
    while window.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let elapsed = window.elapsed();
    let shown = player.stats().frames_shown;
    let big = BIG_ALLOCATIONS.load(Ordering::Relaxed) - warm_up;
    player.pause();
    player.shutdown();
    // Playback must have been running through the window; the bar is 60%
    // of the 30 fps nominal (about 18 frames in one second), so a heavily
    // loaded machine does not fail this allocation test.
    let needed = (30.0 * elapsed.as_secs_f64() * 0.6).floor() as u64;
    assert!(
        shown.saturating_sub(shown_before) >= needed,
        "only {} frames shown in {:.2} s of steady playback",
        shown.saturating_sub(shown_before),
        elapsed.as_secs_f64()
    );
    assert_eq!(
        big, 0,
        "{big} allocations >= 1 MiB during one second of steady playback"
    );
}

/// Seeking into the middle of a long GOP (one keyframe in the 5 s clip)
/// makes the decoder run from frame 0 and skip ~105 frames behind the
/// frontier. A skipped frame is discarded at once, so its buffer must go
/// back to the pool — not be allocated afresh for each of the skipped
/// frames (the decoder's `shown` cache is dropped first for this).
#[test]
fn seeking_past_a_long_gop_recycles_the_skipped_frames() {
    let _guard = allocation_lock();

    let Some(clip_path) = clip_with_gop("pool-seek-longgop.mp4", "300", 5) else {
        return;
    };
    let timeline = timeline_for("longgop", &clip_path, 5);
    let player = Player::open(&timeline, silent_options()).expect("player");
    player.play().expect("play");
    // Warm-up: decode from the only keyframe and publish a few frames.
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(800) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let warm_up = BIG_ALLOCATIONS.load(Ordering::Relaxed);
    assert!(
        warm_up >= 1,
        "the counter must see the frame buffers of the warm-up"
    );
    player.seek(Duration::from_millis(3500));
    let window = Instant::now();
    while window.elapsed() < Duration::from_millis(1200) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let position = player.position();
    let big = BIG_ALLOCATIONS.load(Ordering::Relaxed) - warm_up;
    let frame_pts = player.frame().map(|frame| frame.pts);
    player.pause();
    player.shutdown();
    assert!(
        position >= Duration::from_millis(3400),
        "seek did not land at 3.5 s: position {position:?}"
    );
    assert!(
        frame_pts.is_some_and(|pts| pts >= Duration::from_millis(3300)),
        "no frame at the seek target was published: {frame_pts:?}"
    );
    // Bounded by the queue refill after the seek (measured: 4 with the
    // fix, independent of the GOP length; 109 without it — one fresh
    // buffer per skipped frame of the 105-frame GOP).
    assert!(
        big <= 8,
        "{big} allocations >= 1 MiB while seeking across a 105-frame GOP"
    );
}

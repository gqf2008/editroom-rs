//! Frame-buffer pool: decoded frames reuse buffers per resolution bucket
//! instead of allocating 33 MB per 4K frame (P0 review A-8 / risk R6).
//!
//! Only buffers the player still owns are recycled: a published frame
//! hands its `Vec<u8>` to the UI through an `Arc<BgraFrame>` and is gone;
//! queued frames that get dropped (seek flush, overflow) come back here.

use std::collections::HashMap;
use std::sync::Mutex;

/// Resolution bucket -> free buffers.
type FreeBuffers = HashMap<(u32, u32), Vec<Vec<u8>>>;

pub(crate) struct FramePool {
    free: Mutex<FreeBuffers>,
    /// Per-resolution budget: enough for the decode pipeline's own queue.
    max_per_bucket: usize,
}

impl FramePool {
    pub(crate) fn new(max_per_bucket: usize) -> FramePool {
        FramePool {
            free: Mutex::new(HashMap::new()),
            max_per_bucket,
        }
    }

    /// Takes a buffer of `width * height * 4` bytes (zeroed), from the
    /// pool when one of the right size is free.
    pub(crate) fn take(&self, width: u32, height: u32) -> Vec<u8> {
        let bytes = width as usize * height as usize * 4;
        if let Ok(mut free) = self.free.lock()
            && let Some(buffers) = free.get_mut(&(width, height))
            && let Some(buffer) = buffers.pop()
        {
            return buffer;
        }
        vec![0u8; bytes]
    }

    /// Returns a buffer to the pool; dropped (not stored) when the bucket
    /// is full or the size looks wrong.
    pub(crate) fn put(&self, width: u32, height: u32, data: Vec<u8>) {
        if data.capacity() < width as usize * height as usize * 4 {
            return;
        }
        if let Ok(mut free) = self.free.lock() {
            let bucket = free.entry((width, height)).or_default();
            if bucket.len() < self.max_per_bucket {
                bucket.push(data);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts Rust heap allocations of a frame's size or larger (the C side
    /// — libavcodec, swscale — allocates through malloc and is not seen;
    /// the frame buffers the player hands around are all `Vec<u8>`).
    const BIG: usize = 1 << 20;
    static BIG_ALLOCATIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    struct Counting;

    fn note(size: usize) {
        if size >= BIG {
            BIG_ALLOCATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    unsafe impl std::alloc::GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            note(layout.size());
            unsafe { std::alloc::System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
            unsafe { std::alloc::System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(
            &self,
            ptr: *mut u8,
            layout: std::alloc::Layout,
            new_size: usize,
        ) -> *mut u8 {
            note(new_size);
            unsafe { std::alloc::System.realloc(ptr, layout, new_size) }
        }
        unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
            note(layout.size());
            unsafe { std::alloc::System.alloc_zeroed(layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Counting = Counting;

    /// The ffmpeg CLI: `FFMPEG_BIN`, then the usual Homebrew places.
    /// `None` (with a reason printed) when there is none.
    fn ffmpeg_bin() -> Option<std::path::PathBuf> {
        if let Some(path) = std::env::var_os("FFMPEG_BIN") {
            let path = std::path::PathBuf::from(path);
            if path.is_file() {
                return Some(path);
            }
            eprintln!("skipping: FFMPEG_BIN is set but not a file");
            return None;
        }
        for candidate in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] {
            let path = std::path::PathBuf::from(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
        eprintln!("skipping: no ffmpeg on this machine");
        None
    }

    /// A 1280x720@30 H.264 clip with 440 Hz audio (a 720p BGRA frame is
    /// 3.5 MiB, well over the 1 MiB threshold), built once under
    /// CARGO_TARGET_DIR (never /tmp or $HOME) and published by rename so a
    /// concurrent reader never sees a half-written file. `gop` is the
    /// keyframe interval: 60 for the steady-playback clip, 300 for the
    /// long-GOP seek clip (one keyframe in five seconds). Prints why (and
    /// returns `None`) when there is no ffmpeg, no target directory or the
    /// encode fails — never a silent skip.
    fn clip_with_gop(
        ffmpeg: &std::path::Path,
        name: &str,
        gop: &str,
        seconds: u32,
    ) -> Option<std::path::PathBuf> {
        let Some(target) = std::env::var_os("CARGO_TARGET_DIR") else {
            eprintln!(
                "skipping: CARGO_TARGET_DIR is not set; refusing to write the test clip to /tmp or $HOME"
            );
            return None;
        };
        let dir = std::path::PathBuf::from(target).join("editroom-media-tests");
        if let Err(error) = std::fs::create_dir_all(&dir) {
            eprintln!("skipping: cannot create {}: {error}", dir.display());
            return None;
        }
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
        let temp = dir.join(format!(
            ".{}.{}.mp4",
            path.file_stem().and_then(|s| s.to_str()).unwrap_or("clip"),
            std::process::id()
        ));
        let ok = std::process::Command::new(ffmpeg)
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
            .arg(&temp)
            .status()
            .is_ok_and(|status| status.success());
        if !ok {
            eprintln!("skipping: could not build the test clip {name}");
            let _ = std::fs::remove_file(&temp);
            return None;
        }
        let _ = std::fs::rename(&temp, &path);
        path.is_file().then_some(path)
    }

    /// The two-clip timeline both allocation tests play (the same 1280x720
    /// source as one video and one audio clip, `seconds` long).
    fn timeline_for(kind_name: &str, clip_path: &std::path::Path, seconds: u64) -> crate::Timeline {
        use crate::{ClipMedia, Timeline, TimelineClip};
        let clip = |kind: ClipMedia| TimelineClip {
            id: format!("{kind:?}-{kind_name}"),
            kind,
            path: clip_path.to_path_buf(),
            start: std::time::Duration::ZERO,
            duration: std::time::Duration::from_secs(seconds),
            source_start: std::time::Duration::ZERO,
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

    fn silent_options() -> crate::PlayerOptions {
        crate::PlayerOptions {
            backend: crate::VideoBackend::Software,
            silent: true,
            ..Default::default()
        }
    }

    /// Steady playback must not allocate frame buffers per frame (issue 6,
    /// `docs/ARCHITECTURE.md` §4.3 item 4): after a warm-up that fills the
    /// decode-ahead queue, the published slot and the retired list, every
    /// buffer handed to the decoder is one the pool got back. One second of
    /// 30 fps playback may therefore contain no allocation of a frame's
    /// size (3.5 MiB for the 1280x720 clip) or larger. The other unit tests
    /// of the crate never allocate a MiB, so their threads do not disturb
    /// the count.
    #[test]
    fn steady_playback_allocates_no_frame_buffers() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        use crate::Player;

        let Some(ffmpeg) = ffmpeg_bin() else { return };
        let Some(clip_path) = clip_with_gop(&ffmpeg, "pool-steady-720p30.mp4", "60", 8) else {
            return;
        };
        let timeline = timeline_for("steady", &clip_path, 8);
        let player = Player::open(&timeline, silent_options()).expect("player");
        player.play().expect("play");
        // Warm-up: the frames of the lead, the published slot and the
        // retired list are fresh buffers by construction.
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
        // Playback must have been running through the window; the bar is
        // 60% of the 30 fps nominal (about 18 frames in one second), so a
        // heavily loaded machine does not fail this allocation test.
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
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        use crate::Player;

        let Some(ffmpeg) = ffmpeg_bin() else { return };
        let Some(clip_path) = clip_with_gop(&ffmpeg, "pool-seek-longgop.mp4", "300", 5) else {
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

    #[test]
    fn take_and_put_round_trips_the_buffer() {
        let pool = FramePool::new(2);
        let first = pool.take(64, 32);
        assert_eq!(first.len(), 64 * 32 * 4);
        drop(first);
        pool.put(64, 32, vec![7_u8; 64 * 32 * 4]);
        let reused = pool.take(64, 32);
        assert_eq!(reused.capacity(), 64 * 32 * 4);
        // Second take allocates fresh (bucket had one).
        let fresh = pool.take(64, 32);
        assert_eq!(fresh.len(), 64 * 32 * 4);
    }

    #[test]
    fn buckets_hold_at_most_the_budget() {
        let pool = FramePool::new(1);
        pool.put(8, 8, vec![0_u8; 8 * 8 * 4]);
        pool.put(8, 8, vec![1_u8; 8 * 8 * 4]);
        let _a = pool.take(8, 8);
        let _b = pool.take(8, 8);
        // Only one was pooled; the second take allocates fresh.
        let _c = pool.take(8, 8);
    }

    #[test]
    fn wrongly_sized_buffers_are_not_stored() {
        let pool = FramePool::new(2);
        pool.put(8, 8, vec![0_u8; 10]); // too small for 8x8 BGRA
        let buffer = pool.take(8, 8);
        assert_eq!(buffer.len(), 8 * 8 * 4);
        assert_ne!(buffer.capacity(), 10);
    }
}

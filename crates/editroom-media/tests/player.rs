//! Player integration tests: transport semantics, the clock, clip
//! switching, auto-stop, timeline swaps, and the resource teardown.
//! Everything runs `silent: true` — the audio pipeline and clock are
//! real, the device gets zeros (unattended, locked-screen session).

mod common;

use std::time::{Duration, Instant};

use common::std_clips;
use editroom_media::{ClipMedia, Player, PlayerOptions, Timeline, TimelineClip, VideoBackend};

fn video_clip(path: &std::path::Path, start: f64, duration: f64) -> TimelineClip {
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

fn audio_clip(path: &std::path::Path, start: f64, duration: f64) -> TimelineClip {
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

fn options() -> PlayerOptions {
    PlayerOptions {
        backend: VideoBackend::Software,
        silent: true,
        ..Default::default()
    }
}

/// Waits until `predicate` holds or the deadline passes; returns whether
/// it held.
fn wait_until(deadline: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    predicate()
}

/// Plays two seconds of clip-a with the audio clip driving the clock:
/// the position tracks the wall clock (±50 ms), about 60 frames of the
/// 30 fps source show up, and the published frame is within 1.5 frames
/// of the position.
#[test]
fn playing_two_seconds_tracks_the_wall_clock() {
    let Some(clips) = std_clips() else { return };
    let mut timeline = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    timeline.video.push(video_clip(&clips.clip_a, 0.0, 12.0));
    timeline.audio.push(audio_clip(&clips.clip_a, 0.0, 12.0));

    let player = Player::open(&timeline, options()).expect("player");
    let revision_before = player.frame_revision();
    player.play().expect("play");
    assert!(player.is_playing());

    let wall_start = Instant::now();
    std::thread::sleep(Duration::from_secs_f64(2.0));
    let position = player.position();
    let wall = wall_start.elapsed();
    assert!(
        position.abs_diff(Duration::from_secs_f64(2.0)) <= Duration::from_millis(50),
        "position {position:?} after {wall:?} of wall time"
    );
    assert!(player.is_playing());

    let stats = player.stats();
    assert!(
        (60i64 - stats.frames_shown as i64).abs() <= 2,
        "frames_shown {} after 2 s of 30 fps",
        stats.frames_shown
    );

    // The published frame is the one the playhead should be on.
    if let Some(frame) = player.frame() {
        // clip-a: source_start 0 at timeline 0 → timeline time == frame pts.
        let delta = frame.pts.abs_diff(player.position());
        assert!(
            delta <= Duration::from_secs_f64(1.5 / 30.0),
            "frame pts {:?} vs position {:?}",
            frame.pts,
            player.position()
        );
    }
    assert!(player.frame_revision() > revision_before || player.frame().is_some());
    assert!(
        stats.audio_underruns <= 2,
        "underruns {}",
        stats.audio_underruns
    );
    player.pause();
    player.shutdown();
}

/// Seeks into the middle of the second segment of a two-clip timeline:
/// the published frame comes from clip-c (green title bar) and covers
/// the requested timeline time.
#[test]
fn paused_seek_lands_in_the_second_segment() {
    let Some(clips) = std_clips() else { return };
    let mut timeline = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    // clip-a: 12 s at 30 fps; clip-c: 8 s at 25 fps, on top.
    timeline.video.push(video_clip(&clips.clip_a, 0.0, 12.0));
    timeline.video.push(video_clip(&clips.clip_c, 12.0, 8.0));

    let player = Player::open(&timeline, options()).expect("player");
    player.seek(Duration::from_secs(2));
    wait_until(Duration::from_millis(500), || player.frame().is_some());
    let revision_before = player.frame_revision();

    // Timeline 13.0 s is 1.0 s into clip-c (25 fps source).
    player.seek(Duration::from_secs_f64(13.0));
    assert!(wait_until(Duration::from_secs(2), || {
        player.frame_revision() > revision_before
    }));
    let frame = player.frame().expect("frame after seek");
    let expected_source = Duration::from_secs_f64(1.0);
    assert!(
        frame.pts.abs_diff(expected_source) <= Duration::from_secs_f64(1.0 / 25.0),
        "frame pts {:?} vs expected clip-c source {expected_source:?}",
        frame.pts
    );

    // The clips are told apart by their title bars: clip-c draws a green
    // bar at the bottom, clip-a a red one (BGRA order: blue, green, red).
    let row = (frame.height as usize - 10) * frame.width as usize * 4;
    let pixel = |column: usize| -> (u8, u8, u8) {
        let at = row + column * 4;
        (frame.data[at], frame.data[at + 1], frame.data[at + 2])
    };
    let (_, g, r) = pixel(8);
    assert!(
        i32::from(g) > i32::from(r),
        "clip-c's bar must be green: g={g} r={r}"
    );

    // Going back into the first segment shows the red bar again.
    let revision = player.frame_revision();
    player.seek(Duration::from_secs_f64(5.0));
    assert!(wait_until(Duration::from_secs(2), || {
        player.frame_revision() > revision && player.frame().is_some()
    }));
    let frame = player.frame().expect("frame in first segment");
    let row = (frame.height as usize - 10) * frame.width as usize * 4;
    let at = row + 8 * 4;
    let (b, g, r) = (frame.data[at], frame.data[at + 1], frame.data[at + 2]);
    let _ = b;
    assert!(
        i32::from(r) > i32::from(g),
        "clip-a's bar must be red: g={g} r={r}"
    );
    player.shutdown();
}

/// Playing across a clip boundary keeps the frame flow going (no gap):
/// the shown count advances near the source frame rate and at most two
/// slots come late.
#[test]
fn playing_across_a_boundary_does_not_gap() {
    let Some(clips) = std_clips() else { return };
    let mut timeline = Timeline {
        fps: 25.0,
        ..Default::default()
    };
    timeline.video.push(video_clip(&clips.clip_a, 0.0, 12.0));
    timeline.video.push(video_clip(&clips.clip_c, 12.0, 8.0));

    let player = Player::open(&timeline, options()).expect("player");
    player.seek(Duration::from_secs_f64(11.0));
    wait_until(Duration::from_millis(800), || player.frame().is_some());
    let shown_before = player.stats().frames_shown;

    player.play().expect("play across the boundary");
    std::thread::sleep(Duration::from_secs_f64(1.5));
    let stats = player.stats();
    let shown_delta = stats.frames_shown - shown_before;
    // 1.5 s across the 30→25 fps boundary ≈ 40 frames; be generous for
    // startup, strict about gaps.
    assert!(
        shown_delta >= 30,
        "only {shown_delta} frames in 1.5 s across the boundary"
    );
    assert!(
        stats.frames_late <= 2,
        "late slots {} (shown {shown_delta})",
        stats.frames_late
    );
    assert!(player.is_playing());
    player.pause();
    player.shutdown();
}

/// Reaching the end stops the transport at exactly the duration.
#[test]
fn reaching_the_end_stops_at_the_end() {
    let Some(clips) = std_clips() else { return };
    let mut timeline = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    timeline.video.push(video_clip(&clips.clip_a, 0.0, 2.0));
    timeline.audio.push(audio_clip(&clips.clip_a, 0.0, 2.0));

    let player = Player::open(&timeline, options()).expect("player");
    player.play().expect("play");
    assert!(wait_until(Duration::from_secs(4), || !player.is_playing()));
    assert_eq!(player.position(), Duration::from_secs(2));
    // Play again after the end restarts from zero.
    player.play().expect("play from the end");
    std::thread::sleep(Duration::from_millis(200));
    let position = player.position();
    assert!(
        position < Duration::from_millis(400),
        "restart position {position:?}"
    );
    player.shutdown();
}

/// A timeline swap during playback continues without interruption.
#[test]
fn swapping_the_timeline_mid_play_does_not_interrupt() {
    let Some(clips) = std_clips() else { return };
    let mut first = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    first.video.push(video_clip(&clips.clip_a, 0.0, 12.0));
    first.audio.push(audio_clip(&clips.clip_a, 0.0, 12.0));

    let player = Player::open(&first, options()).expect("player");
    player.play().expect("play");
    std::thread::sleep(Duration::from_millis(500));
    assert!(player.is_playing());

    let mut second = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    second.video.push(video_clip(&clips.clip_b, 0.0, 10.0));
    player.set_timeline(&second).expect("set_timeline");
    std::thread::sleep(Duration::from_millis(500));
    assert!(player.is_playing(), "still playing after the swap");
    let position = player.position();
    assert!(
        position >= Duration::from_millis(800),
        "position kept advancing: {position:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    let later = player.position();
    assert!(later > position, "position {position:?} then {later:?}");
    player.shutdown();
}

/// An off-speed clip neither plays nor breaks anything; it is counted.
#[test]
fn off_speed_clips_are_counted_and_skipped() {
    let Some(clips) = std_clips() else { return };
    let mut timeline = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    let mut clip = video_clip(&clips.clip_a, 0.0, 2.0);
    clip.speed = 2.0;
    timeline.video.push(clip);

    let player = Player::open(&timeline, options()).expect("player");
    player.seek(Duration::from_secs(1));
    wait_until(Duration::from_millis(800), || player.frame_revision() > 0);
    assert!(player.frame().is_none(), "an off-speed clip shows nothing");
    assert_eq!(player.stats().unsupported_clips, 1);
    player.shutdown();
}

/// Dropping the last handle joins the workers within a second. (The
/// thread-alive counter is crate-internal, so this runs as a unit test in
/// `player.rs`; here we cover the public behavior: after drop, `open`
/// works again immediately and nothing hangs.)
#[test]
fn dropping_the_player_releases_everything() {
    let Some(clips) = std_clips() else { return };
    let mut timeline = Timeline {
        fps: 30.0,
        ..Default::default()
    };
    timeline.video.push(video_clip(&clips.clip_a, 0.0, 12.0));
    let player = Player::open(&timeline, options()).expect("player");
    player.play().expect("play");
    std::thread::sleep(Duration::from_millis(200));
    player.shutdown();
    // Open again right away: the audio device must have been released.
    let again = Player::open(&timeline, options());
    assert!(
        again.is_ok(),
        "reopening after shutdown failed: {:?}",
        again.err()
    );
    again.unwrap().shutdown();
}

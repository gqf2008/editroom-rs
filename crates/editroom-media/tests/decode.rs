//! Video decode integration tests: sequential counts, frame_at coverage
//! semantics, seek equivalence, rotation, 10-bit, HEVC, backend fallback.

mod common;

use std::time::Duration;

use common::{distinct_colors, frame_hash, rotated_clip, std_clips, ten_bit_clip};
use editroom_media::{VideoBackend, VideoDecoder, thumbnail};

/// pts the timeline expects for source time `t` at `fps`: the last frame
/// with pts <= t (`floor`), plus a half-frame tolerance for container
/// rounding.
fn expected_pts(t: f64, fps: f64) -> Duration {
    let index = ((t * fps).floor() as i64).max(0);
    Duration::from_secs_f64(index as f64 / fps)
}

fn assert_pts_close(actual: Duration, expected: Duration, fps: f64, context: &str) {
    let half = Duration::from_secs_f64(0.5 / fps);
    assert!(
        actual.abs_diff(expected) <= half,
        "{context}: pts {actual:?} not within ±half frame of {expected:?}"
    );
}

#[test]
fn next_frame_counts_every_frame_of_clip_a() {
    let Some(clips) = std_clips() else { return };
    let mut decoder = VideoDecoder::open(&clips.clip_a, VideoBackend::Software).unwrap();
    assert_eq!(decoder.backend(), VideoBackend::Software);
    assert_eq!(decoder.fallback_reason(), None);
    let frames_in_stream = decoder.info().video.as_ref().unwrap().frame_count.unwrap();
    let mut count = 0u64;
    let mut last_pts = Duration::ZERO;
    while let Some(frame) = decoder.next_frame().unwrap() {
        assert_eq!((frame.width, frame.height), (1280, 720));
        assert!(distinct_colors(&frame, 97) > 8, "frame {count} looks blank");
        last_pts = frame.pts;
        count += 1;
    }
    assert_eq!(count, frames_in_stream, "decoded count vs container count");
    // The flush must not lose the tail: the final frame is the last one of
    // a 12 s 30 fps clip.
    assert_pts_close(
        last_pts,
        Duration::from_secs_f64(359.0 / 30.0),
        30.0,
        "tail",
    );
}

#[test]
fn next_frame_counts_every_frame_of_the_hevc_clip() {
    let Some(clips) = std_clips() else { return };
    let mut decoder = VideoDecoder::open(&clips.clip_c, VideoBackend::Software).unwrap();
    let frames_in_stream = decoder.info().video.as_ref().unwrap().frame_count.unwrap();
    assert_eq!(frames_in_stream, 200, "container says 200");
    let mut count = 0u64;
    while decoder.next_frame().unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, 200);
}

#[test]
fn frame_at_hits_the_expected_frames() {
    let Some(clips) = std_clips() else { return };
    let mut decoder = VideoDecoder::open(&clips.clip_a, VideoBackend::Software).unwrap();

    for t in [0.0, 1.0 / 60.0, 0.05, 0.5, 3.1666, 8.0, 11.999] {
        let frame = decoder.frame_at(Duration::from_secs_f64(t)).unwrap();
        assert_pts_close(frame.pts, expected_pts(t, 30.0), 30.0, &format!("t={t}"));
    }

    // Before the first frame: the first frame shows.
    let frame = decoder.frame_at(Duration::ZERO).unwrap();
    assert_pts_close(frame.pts, Duration::ZERO, 30.0, "before-first");

    // Past the end: the final frame shows.
    let frame = decoder.frame_at(Duration::from_secs(60)).unwrap();
    assert_pts_close(
        frame.pts,
        Duration::from_secs_f64(359.0 / 30.0),
        30.0,
        "past-end",
    );

    // Asking again past the end keeps answering the final frame.
    let again = decoder.frame_at(Duration::from_secs(60)).unwrap();
    assert_eq!(again.pts, frame.pts);

    // Scrubbing back into the frame already shown returns the same picture.
    let at_half = decoder.frame_at(Duration::from_secs_f64(0.5)).unwrap();
    let repeat = decoder.frame_at(Duration::from_secs_f64(0.5)).unwrap();
    assert_eq!(at_half.pts, repeat.pts);
    assert_eq!(at_half.data, repeat.data);
}

/// Frame-level hash equality: seek+decode must reproduce the sequential
/// pass pixel for pixel.
#[test]
fn seek_reproduces_the_sequential_decode() {
    let Some(clips) = std_clips() else { return };
    let fps = 30.0;
    let mut sequential = VideoDecoder::open(&clips.clip_a, VideoBackend::Software).unwrap();
    let mut hashes = std::collections::HashMap::new();
    let mut index = 0i64;
    while let Some(frame) = sequential.next_frame().unwrap() {
        hashes.insert(index, frame_hash(&frame));
        index += 1;
    }
    assert_eq!(hashes.len() as i64, index);

    for t in [3.2_f64, 6.7, 9.9] {
        let mut decoder = VideoDecoder::open(&clips.clip_a, VideoBackend::Software).unwrap();
        let frame = decoder.frame_at(Duration::from_secs_f64(t)).unwrap();
        let expected_index = ((t * fps).floor() as i64).max(0);
        assert_pts_close(
            frame.pts,
            Duration::from_secs_f64(expected_index as f64 / fps),
            fps,
            &format!("seek t={t}"),
        );
        let hash = frame_hash(&frame);
        let sequential_hash = hashes[&expected_index];
        assert_eq!(
            hash, sequential_hash,
            "frame_at({t}) hash differs from the sequential frame {expected_index}"
        );
    }
}

/// After a seek, sequential decoding resumes from the keyframe before the
/// target and stays on the frame grid (`seek` is the primitive; `frame_at`
/// is the one that skips to the exact frame).
#[test]
fn next_frame_after_seek_stays_on_grid() {
    let Some(clips) = std_clips() else { return };
    let mut decoder = VideoDecoder::open(&clips.clip_a, VideoBackend::Software).unwrap();
    decoder.seek(Duration::from_secs_f64(5.0)).unwrap();
    // GOP is 2 s: the keyframe at or before 5 s is at 4.0 s.
    let first = decoder.next_frame().unwrap().expect("frames after seek");
    assert_pts_close(
        first.pts,
        Duration::from_secs(4),
        30.0,
        "keyframe after seek",
    );
    // Continue on the grid, counted in integer frames to keep the expected
    // pts free of float accumulation.
    let first_index = (first.pts.as_secs_f64() * 30.0).round() as i64;
    for k in 1..=3 {
        let frame = decoder.next_frame().unwrap().expect("frames after seek");
        let expected = Duration::from_secs_f64((first_index + k) as f64 / 30.0);
        assert_pts_close(frame.pts, expected, 30.0, "post-seek next_frame");
    }
}
/// The VideoToolbox request engages FFmpeg's hwaccel for H.264 on this
/// machine (Apple silicon); a frame decoded via hardware matches the
/// software decode of the same frame (PSNR >= 40 dB).
#[test]
fn videotoolbox_engages_for_h264_and_matches_software() {
    let Some(clips) = std_clips() else { return };
    let mut hw = match VideoDecoder::open(&clips.clip_a, VideoBackend::VideoToolbox) {
        Ok(decoder) => decoder,
        Err(error) => {
            eprintln!("skipping: VideoToolbox open failed: {error}");
            return;
        }
    };
    let hw_frame = hw.frame_at(Duration::from_secs_f64(1.0)).expect("hw frame");
    if hw.backend() != VideoBackend::VideoToolbox {
        let reason = hw.fallback_reason().unwrap_or_default();
        eprintln!("skipping: VideoToolbox did not engage here: {reason}");
        return;
    }
    let mut sw = VideoDecoder::open(&clips.clip_a, VideoBackend::Software).unwrap();
    let sw_frame = sw.frame_at(Duration::from_secs_f64(1.0)).expect("sw frame");
    assert_eq!(hw_frame.pts, sw_frame.pts);
    if let Some(db) = common::psnr(&hw_frame, &sw_frame) {
        assert!(db >= 40.0, "hw vs sw PSNR {db:.1} dB");
    }

    // HEVC engages as well.
    let mut hevc = VideoDecoder::open(&clips.clip_c, VideoBackend::VideoToolbox).unwrap();
    let _ = hevc
        .frame_at(Duration::from_secs(1))
        .expect("hevc hw frame");
    if hevc.backend() != VideoBackend::VideoToolbox {
        eprintln!(
            "note: HEVC did not engage VideoToolbox: {:?}",
            hevc.fallback_reason()
        );
    }
}

/// An input VideoToolbox has no hwaccel for (MPEG-4 Part 2) falls back to
/// software with a stated reason, and still decodes.
#[test]
fn videotoolbox_falls_back_for_unsupported_input() {
    let Some(path) = common::mpeg4_clip() else {
        return;
    };
    let mut decoder = match VideoDecoder::open(&path, VideoBackend::VideoToolbox) {
        Ok(decoder) => decoder,
        Err(error) => {
            eprintln!("skipping: open failed: {error}");
            return;
        }
    };
    let frame = decoder
        .frame_at(Duration::from_secs_f64(0.5))
        .expect("mpeg4 still decodes (software)");
    assert_eq!((frame.width, frame.height), (320, 240));
    assert_eq!(decoder.backend(), VideoBackend::Software);
    let reason = decoder
        .fallback_reason()
        .expect("a reason for the fallback");
    assert!(reason.contains("VideoToolbox"), "{reason}");
}

/// Container rotation: the display matrix swaps the handed-out dimensions.
#[test]
fn rotated_metadata_swaps_dimensions() {
    let Some(path) = rotated_clip() else { return };
    let mut decoder = VideoDecoder::open(&path, VideoBackend::Software).unwrap();
    // The container was written with `-display_rotation 90` (90 degrees
    // counter-clockwise per FFmpeg's convention); clockwise that is 270.
    assert_eq!(
        decoder.info().video.as_ref().unwrap().rotation_degrees,
        270,
        "cw normalization of a 90 ccw matrix"
    );
    assert_eq!(
        (
            decoder.info().video.as_ref().unwrap().width,
            decoder.info().video.as_ref().unwrap().height
        ),
        (320, 240),
        "the stored stream stays landscape"
    );
    let frame = decoder.frame_at(Duration::from_secs(1)).unwrap();
    assert_eq!(frame.width, 240, "rotated width is the stored height");
    assert_eq!(frame.height, 320, "rotated height is the stored width");
    assert!(distinct_colors(&frame, 7) > 8, "rotated frame looks blank");
}

/// 10-bit sources decode to 8-bit BGRA.
#[test]
fn ten_bit_source_decodes_to_bgra() {
    let Some(path) = ten_bit_clip() else { return };
    let info = editroom_media::probe(&path).unwrap();
    let video = info.video.as_ref().unwrap();
    assert_eq!(video.bit_depth, 10);
    let mut decoder = VideoDecoder::open(&path, VideoBackend::Software).unwrap();
    let frame = decoder.frame_at(Duration::from_secs_f64(0.5)).unwrap();
    assert_eq!((frame.width, frame.height), (640, 360));
    assert!(distinct_colors(&frame, 5) > 8, "10-bit decode looks blank");
}

/// Thumbnails: right size, real content.
#[test]
fn thumbnail_is_sized_and_not_blank() {
    let Some(clips) = std_clips() else { return };
    let thumb = thumbnail(&clips.clip_a, Duration::from_secs(5), 320).unwrap();
    assert!(thumb.width <= 320, "width {}", thumb.width);
    assert_eq!(thumb.width, 320, "720p into 320 must use the full width");
    let expected_height = (u64::from(thumb.width) * 720 / 1280) as u32;
    assert_eq!(thumb.height, expected_height);
    assert!(distinct_colors(&thumb, 3) > 16, "thumbnail looks blank");
    assert_pts_close(thumb.pts, Duration::from_secs(5), 30.0, "thumbnail pts");
}

/// Issue 17: an open-GOP HEVC stream (libx265 `open-gop=1`) starts a GOP
/// with a CRA picture whose dts can be at or before a target while its pts
/// is after it, with leading (RASL) pictures between the previous keyframe
/// and the CRA in presentation order. Seeking to a target before the CRA
/// must land on the previous keyframe and decode forward to the frame that
/// covers the target — not jump to the CRA (which is later than the target).
///
/// Fixture: `common::open_gop_hevc_clip()` — skipped with a printed reason
/// (stderr, `--nocapture`) when the machine's ffmpeg/libx265 cannot produce
/// an open-GOP stream; `open_gop_hevc_fixture_builds_here` (ignored) asserts
/// the fixture environment by hand. Timestamps from ffprobe (6 decimals)
/// are compared with a half-frame tolerance so rounding can never flake.
#[test]
fn open_gop_hevc_seek_before_a_cra_returns_the_covering_frame() {
    let Some(clip) = common::open_gop_hevc_clip() else {
        return;
    };
    let fps = 30.0;
    let half_frame = Duration::from_secs_f64(0.5 / fps);
    // Sequential reference: every frame's pts and pixel hash.
    let mut sequential = VideoDecoder::open(&clip.path, VideoBackend::Software).unwrap();
    let mut hashes = std::collections::HashMap::new();
    let mut frames: Vec<(Duration, u64)> = Vec::new();
    while let Some(frame) = sequential.next_frame().unwrap() {
        hashes.insert(frame.pts, common::frame_hash(&frame));
        frames.push((frame.pts, common::frame_hash(&frame)));
    }
    frames.sort_by_key(|(pts, _)| *pts);
    let cra = Duration::from_secs_f64(clip.cra_pts);
    let previous_keyframe = Duration::from_secs_f64(clip.previous_keyframe_pts);
    assert!(
        previous_keyframe + half_frame < cra,
        "fixture keyframes: previous {previous_keyframe:?}, CRA {cra:?}"
    );

    // Targets strictly between the previous keyframe and the CRA, and in
    // particular inside the (dts(CRA), pts(CRA)) window — there FFmpeg's
    // dts-based backward seek picks the CRA, which lies *after* the target.
    let span = (cra - previous_keyframe).as_secs_f64();
    let mut targets = vec![
        Duration::from_secs_f64(clip.previous_keyframe_pts + span * 0.25),
        Duration::from_secs_f64(clip.previous_keyframe_pts + span * 0.5),
    ];
    for back in [0.15_f64, 0.05] {
        targets.push(Duration::from_secs_f64(clip.cra_pts - back));
    }
    for target in targets {
        let expected = frames
            .iter()
            .rev()
            .find(|(pts, _)| *pts <= target)
            .map(|(pts, _)| *pts)
            .expect("a frame covers the target");
        assert!(
            expected + half_frame <= cra,
            "the covering frame {expected:?} must lie before the CRA {cra:?}"
        );
        assert!(
            expected + half_frame >= previous_keyframe,
            "the covering frame {expected:?} must lie at or after the previous keyframe {previous_keyframe:?}"
        );

        // frame_at: returns the covering frame with the sequential pixels.
        let mut decoder = VideoDecoder::open(&clip.path, VideoBackend::Software).unwrap();
        let frame = decoder.frame_at(target).expect("frame_at succeeds");
        assert_eq!(
            frame.pts, expected,
            "frame_at({target:?}) returned pts {:?}, expected {expected:?} (CRA is {cra:?})",
            frame.pts
        );
        assert_eq!(
            common::frame_hash(&frame),
            hashes[&expected],
            "frame_at({target:?}) pixels differ from the sequential decode"
        );

        // seek: decoding resumes at the keyframe at or before the target in
        // presentation time, and decoding forward reaches the covering frame.
        let mut decoder = VideoDecoder::open(&clip.path, VideoBackend::Software).unwrap();
        decoder.seek(target).unwrap();
        let mut frame = decoder.next_frame().unwrap().expect("a frame after seek");
        assert!(
            frame.pts <= target + half_frame,
            "seek({target:?}) resumed at pts {:?}, after the target",
            frame.pts
        );
        assert!(
            frame.pts.abs_diff(previous_keyframe) <= half_frame,
            "seek({target:?}) resumed at pts {:?}, expected the previous keyframe {previous_keyframe:?}",
            frame.pts
        );
        while frame.pts < expected {
            frame = decoder
                .next_frame()
                .unwrap()
                .expect("decoding forward after seek");
        }
        assert_eq!(frame.pts, expected);
        assert_eq!(common::frame_hash(&frame), hashes[&expected]);

        // frame_at at the CRA still lands on it (with the sequential pixels).
        let cra_frame = frames
            .iter()
            .map(|(pts, _)| *pts)
            .min_by_key(|pts| pts.abs_diff(cra))
            .expect("a frame near the CRA");
        assert!(cra_frame.abs_diff(cra) <= half_frame);
        let after = decoder.frame_at(cra).unwrap();
        assert_eq!(after.pts, cra_frame, "the CRA itself still decodes");
        assert_eq!(common::frame_hash(&after), hashes[&cra_frame]);
    }
}

/// Verifies on demand that this machine's ffmpeg/libx265 still produces the
/// open-GOP fixture (the test above skips, printing the reason, when it
/// cannot). Run by hand:
/// `cargo test -p editroom-media --test decode -- --ignored --exact open_gop_hevc_fixture_builds_here --nocapture`
#[test]
#[ignore = "needs ffmpeg with libx265 producing an open-GOP CRA; run to verify the fixture environment"]
fn open_gop_hevc_fixture_builds_here() {
    let clip = common::open_gop_hevc_clip()
        .expect("this machine must provide a libx265 open-GOP HEVC fixture");
    assert!(clip.cra_pts > clip.previous_keyframe_pts);
}

/// Issue 41: the open-GOP HEVC seek rewind lives in `VideoDecoder` and is
/// backend-agnostic, but it had only been exercised on the software decoder.
/// When VideoToolbox engages for the same open-GOP fixture (the HEVC
/// hardware decoder on this Mac), seeking before a CRA must land on the
/// previous keyframe and decode forward to the frame covering the target,
/// exactly like the software backend; the hardware pixels are compared to
/// the software decode of that frame (PSNR, not bit-exact: the hardware
/// path round-trips through NV12). When VideoToolbox does not engage (no
/// device, unsupported input, or the decoder refuses the stream) the test
/// prints the reason and returns rather than faking a pass — the software
/// test above still covers the seek logic.
#[test]
fn open_gop_hevc_seek_before_a_cra_returns_the_covering_frame_on_videotoolbox() {
    let Some(clip) = common::open_gop_hevc_clip() else {
        return;
    };
    let fps = 30.0;
    let half_frame = Duration::from_secs_f64(0.5 / fps);
    // Software reference: every frame's pts and pixels, in presentation
    // order (sorted by pts; the software decoder hands frames out in order,
    // but sorting keeps the reference independent of that).
    let mut sequential = VideoDecoder::open(&clip.path, VideoBackend::Software).unwrap();
    let mut reference: Vec<(Duration, editroom_media::BgraFrame)> = Vec::new();
    while let Some(frame) = sequential.next_frame().unwrap() {
        reference.push((frame.pts, frame));
    }
    reference.sort_by_key(|(pts, _)| *pts);
    assert!(reference.len() > 60, "a 4 s 30 fps fixture has ~120 frames");

    /// How the hardware frames compared with the software decode:
    /// pixel-identical frames are counted as such (not as a synthetic dB
    /// value), the rest go through PSNR and the 35 dB floor.
    #[derive(Default)]
    struct Comparisons {
        identical: usize,
        probed: usize,
        min_psnr: Option<f64>,
    }
    fn assert_hw_frame_matches(
        frame: &editroom_media::BgraFrame,
        expected: &editroom_media::BgraFrame,
        context: &str,
        comparisons: &mut Comparisons,
    ) {
        assert_eq!(
            (frame.width, frame.height),
            (expected.width, expected.height),
            "{context}: hw frame size differs from software"
        );
        if frame.data == expected.data {
            // Same bytes: the strongest equality, reported as identical
            // rather than as a PSNR sentinel.
            comparisons.identical += 1;
            return;
        }
        let db = common::psnr(frame, expected).expect("differing frames have a PSNR");
        assert!(
            db >= 35.0,
            "{context}: hw vs sw PSNR {db:.1} dB (expected the same picture)"
        );
        comparisons.probed += 1;
        comparisons.min_psnr = Some(match comparisons.min_psnr {
            Some(previous) => previous.min(db),
            None => db,
        });
    }
    let mut comparisons = Comparisons::default();

    let mut decoder = match VideoDecoder::open(&clip.path, VideoBackend::VideoToolbox) {
        Ok(decoder) => decoder,
        Err(error) => {
            eprintln!("skipping VideoToolbox open-GOP test: open failed: {error}");
            return;
        }
    };
    // The first frame settles whether the decoder actually engaged the
    // hardware (some decoders only call get_format on the first frame).
    let _ = decoder
        .frame_at(Duration::from_secs_f64(0.5))
        .expect("hw frame");
    if decoder.backend() != VideoBackend::VideoToolbox {
        eprintln!(
            "skipping VideoToolbox open-GOP test: hardware backend did not engage: {:?}",
            decoder.fallback_reason()
        );
        return;
    }

    let cra = Duration::from_secs_f64(clip.cra_pts);
    let previous_keyframe = Duration::from_secs_f64(clip.previous_keyframe_pts);
    let span = (cra - previous_keyframe).as_secs_f64();
    let mut targets = vec![
        Duration::from_secs_f64(clip.previous_keyframe_pts + span * 0.25),
        Duration::from_secs_f64(clip.previous_keyframe_pts + span * 0.5),
    ];
    for back in [0.15_f64, 0.05] {
        targets.push(Duration::from_secs_f64(clip.cra_pts - back));
    }
    let targets_count = targets.len();
    for target in targets {
        let (expected_pts, expected_frame) = reference
            .iter()
            .rev()
            .find(|(pts, _)| *pts <= target)
            .map(|(pts, frame)| (*pts, frame))
            .expect("a frame covers the target");
        assert!(
            expected_pts + half_frame <= cra,
            "the covering frame {expected_pts:?} must lie before the CRA {cra:?}"
        );
        let context = format!("VideoToolbox target {target:?}");

        // frame_at: the covering frame, with the software decode's picture.
        let mut decoder = VideoDecoder::open(&clip.path, VideoBackend::VideoToolbox).unwrap();
        let frame = decoder.frame_at(target).expect("frame_at succeeds");
        assert_eq!(
            decoder.backend(),
            VideoBackend::VideoToolbox,
            "{context}: fell back to software: {:?}",
            decoder.fallback_reason()
        );
        assert_eq!(
            frame.pts, expected_pts,
            "{context}: frame_at returned pts {:?}, expected {expected_pts:?} (CRA is {cra:?})",
            frame.pts
        );
        assert_hw_frame_matches(&frame, expected_frame, &context, &mut comparisons);

        // seek: resumes at the previous keyframe and decodes forward to the
        // covering frame.
        let mut decoder = VideoDecoder::open(&clip.path, VideoBackend::VideoToolbox).unwrap();
        decoder.seek(target).unwrap();
        let mut frame = decoder.next_frame().unwrap().expect("a frame after seek");
        assert!(
            frame.pts <= target + half_frame,
            "{context}: seek resumed at pts {:?}, after the target",
            frame.pts
        );
        assert!(
            frame.pts.abs_diff(previous_keyframe) <= half_frame,
            "{context}: seek resumed at pts {:?}, expected the previous keyframe {previous_keyframe:?}",
            frame.pts
        );
        while frame.pts < expected_pts {
            frame = decoder
                .next_frame()
                .unwrap()
                .expect("decoding forward after seek");
        }
        assert_eq!(
            frame.pts, expected_pts,
            "{context}: decoding forward after seek passed the covering frame"
        );
        assert_hw_frame_matches(&frame, expected_frame, &context, &mut comparisons);

        // The CRA itself still decodes after the rewind.
        let cra_frame = reference
            .iter()
            .min_by_key(|(pts, _)| pts.abs_diff(cra))
            .expect("a frame near the CRA");
        assert!(cra_frame.0.abs_diff(cra) <= half_frame);
        let after = decoder.frame_at(cra).unwrap();
        assert_eq!(
            after.pts, cra_frame.0,
            "{context}: frame_at(CRA) returned pts {:?}, expected {:?}",
            after.pts, cra_frame.0
        );
        assert_hw_frame_matches(&after, &cra_frame.1, &context, &mut comparisons);
    }
    let total = comparisons.identical + comparisons.probed;
    let match_summary = match comparisons.min_psnr {
        None => format!("all {total} frames pixel-identical with the software decode"),
        Some(min) => format!(
            "{} frames pixel-identical, {} compared (min PSNR {min:.1} dB, floor 35 dB)",
            comparisons.identical, comparisons.probed
        ),
    };
    eprintln!(
        "VideoToolbox open-GOP: hardware backend engaged for {}; {} targets matched the software \
         covering frames ({match_summary})",
        clip.path.display(),
        targets_count,
    );
}

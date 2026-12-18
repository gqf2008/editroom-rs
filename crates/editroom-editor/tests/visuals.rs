//! The background caches: posters, filmstrips and waveforms come back
//! through `poll_jobs`, requests are coalesced, stale results are dropped,
//! failures are reported once, and the still frame follows the newest ask.

mod common;

use std::time::{Duration, Instant};

use common::{case_dir, editor_with_sequence, fixtures, wait_for_jobs};
use editroom_editor::{Edge, Editor};
use editroom_project::ClipKind;

/// Reads the editor until every job is done; generous, decoding is real.
const WAIT: Duration = Duration::from_secs(120);

fn clips_of_kind(editor: &Editor, kind: ClipKind) -> Vec<editroom_project::ClipId> {
    editor
        .project()
        .clips
        .iter()
        .filter(|clip| clip.kind == kind)
        .map(|clip| clip.id)
        .collect()
}

fn first_video_clip(editor: &Editor) -> editroom_project::ClipId {
    let v1 = editor.project().video_tracks[0].id;
    let mut clips: Vec<_> = editor
        .project()
        .clips
        .iter()
        .filter(|clip| clip.track_id == v1 && clip.kind == ClipKind::Video)
        .collect();
    clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    clips[0].id
}

#[test]
fn poll_jobs_collects_posters_strips_and_waveforms() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let clips: Vec<_> = editor.project().clips.iter().map(|clip| clip.id).collect();
    let pictures = clips_of_kind(&editor, ClipKind::Video);
    let voices = clips_of_kind(&editor, ClipKind::Audio);
    assert_eq!((pictures.len(), voices.len()), (3, 4));
    assert!(editor.pending_jobs() >= 3, "the posters import queued");

    for clip in &clips {
        editor.request_filmstrip(*clip, 8, 48);
        editor.request_waveform(*clip, 50);
    }
    let arrived = wait_for_jobs(&mut editor, WAIT);
    assert!(
        arrived >= 3 + pictures.len() + clips.len(),
        "arrived {arrived}"
    );
    assert!(
        editor.last_job_error().is_none(),
        "{:?}",
        editor.last_job_error()
    );

    // Posters: the three pictures have one at the source's own size (never
    // upscaled to the 480 asked for); the audio file has none.
    let library = editor.library();
    for item in &library[..3] {
        let thumb = item.thumb.as_ref().expect("a poster");
        assert_eq!((thumb.width, thumb.height), (320, 180));
        assert!(
            thumb.data.iter().any(|byte| *byte != 0),
            "a picture, not blank"
        );
    }
    assert!(library[3].thumb.is_none(), "audio has no poster");

    // Filmstrips: eight frames, all 48 tall, times ascending, real pixels.
    for clip in &pictures {
        let strip = editor.clip_visuals(*clip).filmstrip.expect("filmstrip");
        assert_eq!(strip.frames.len(), 8);
        assert_eq!(strip.source_times.len(), 8);
        assert!(strip.source_times.windows(2).all(|pair| pair[0] <= pair[1]));
        for frame in &strip.frames {
            assert_eq!(frame.height, 48);
            assert_eq!(frame.width, 85, "320×180 scaled to 48 tall");
            assert!(frame.data.len() == 85 * 48 * 4);
        }
        assert!(
            strip
                .frames
                .iter()
                .any(|frame| frame.data.iter().any(|b| *b != 0))
        );
    }

    // Waveforms: every clip has sound here (the videos carry a tone).
    for clip in &clips {
        let wave = editor.clip_visuals(*clip).waveform.expect("waveform");
        assert_eq!(wave.peaks_per_second, 50);
        let expected = (editor.project().clip(*clip).expect("clip").duration * 50.0) as usize;
        assert!(
            (expected..=expected + 2).contains(&wave.max.len()),
            "{} buckets for {expected} expected",
            wave.max.len()
        );
        assert!(
            wave.max.iter().any(|peak| *peak > 0.05),
            "a tone, not silence"
        );
    }
    assert!(
        editor.clip_visuals(voices[3]).filmstrip.is_none(),
        "an audio-only clip has no filmstrip"
    );
    assert_eq!(editor.poll_jobs(), 0, "everything was collected");
    assert_eq!(editor.pending_jobs(), 0);
}

#[test]
fn repeated_requests_are_coalesced_to_the_newest() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    wait_for_jobs(&mut editor, WAIT);
    let clip = first_video_clip(&editor);
    let voice = clips_of_kind(&editor, ClipKind::Audio)[3];
    let asset = editor.project().assets[0].id;

    editor.request_filmstrip(clip, 6, 40);
    for _ in 0..20 {
        editor.request_filmstrip(clip, 12, 60);
    }
    editor.request_waveform(clip, 40);
    editor.request_waveform(clip, 40);
    editor.request_thumbnail(asset, 640);
    editor.request_thumbnail(asset, 640);
    assert_eq!(editor.pending_jobs(), 3, "one job per clip or asset");

    // A clip that is not there, or has no picture, queues nothing.
    let stranger = editor.add_marker(50.0, "stranger").expect("marker").id;
    editor.request_filmstrip(stranger, 8, 48);
    editor.request_filmstrip(voice, 8, 48);
    editor.request_waveform(stranger, 40);
    editor.request_thumbnail(stranger, 100);
    editor.request_filmstrip(clip, 0, 48);
    editor.request_waveform(clip, 0);
    assert_eq!(editor.pending_jobs(), 3);

    wait_for_jobs(&mut editor, WAIT);
    let strip = editor.clip_visuals(clip).filmstrip.expect("filmstrip");
    assert_eq!(
        (strip.max_frames, strip.height),
        (12, 60),
        "the newest request won"
    );
    let thumb = editor.library()[0].thumb.clone().expect("poster");
    assert_eq!(
        thumb.width, 320,
        "the wider request was made; the 320 px source caps it"
    );

    // The same requests again are answered from the cache.
    editor.request_filmstrip(clip, 12, 60);
    editor.request_waveform(clip, 40);
    editor.request_thumbnail(asset, 640);
    editor.request_thumbnail(asset, 200);
    assert_eq!(editor.pending_jobs(), 0);
}

#[test]
fn a_trim_makes_the_stale_strip_go_and_the_clip_may_ask_again() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let clip = first_video_clip(&editor);
    editor.request_filmstrip(clip, 8, 48);
    wait_for_jobs(&mut editor, WAIT);
    let strip = editor.clip_visuals(clip).filmstrip.expect("filmstrip");
    assert!(strip.source_times.last().expect("last") >= &Duration::from_secs(3));

    editor.trim(clip, Edge::Tail, 2.0).expect("trim");
    assert!(
        editor.clip_visuals(clip).filmstrip.is_none(),
        "the strip was made for a range the clip no longer plays"
    );
    editor.poll_jobs();
    editor.request_filmstrip(clip, 8, 48);
    assert_eq!(editor.pending_jobs(), 1);
    wait_for_jobs(&mut editor, WAIT);
    let strip = editor.clip_visuals(clip).filmstrip.expect("a new strip");
    assert!(
        strip.source_times.last().expect("last") <= &Duration::from_millis(2001),
        "covers the trimmed range: {:?}",
        strip.source_times
    );

    // A result for a clip deleted while it decoded is dropped on arrival.
    let second = clips_of_kind(&editor, ClipKind::Video)[1];
    editor.request_filmstrip(second, 30, 48);
    editor.delete(&[second], false).expect("delete");
    wait_for_jobs(&mut editor, WAIT);
    assert!(editor.clip_visuals(second).filmstrip.is_none());
    assert_eq!(
        editor.pending_jobs(),
        0,
        "the dead request is not out any more"
    );
}

#[test]
fn a_failed_job_is_reported_once_and_not_retried_for_the_same_request() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    // A copy, so the shared fixture stays for the other tests.
    let dir = case_dir("failing");
    let copy = dir.join("clip1.mp4");
    std::fs::copy(&fixtures.clip1, &copy).expect("copy");
    let mut editor = Editor::empty();
    let added = editor.import(std::slice::from_ref(&copy)).added;
    assert_eq!(added.len(), 1);
    std::fs::remove_file(&copy).expect("the file goes away before the poster is made");

    wait_for_jobs(&mut editor, WAIT);
    let error = editor.last_job_error().expect("the failure is reported");
    assert!(
        matches!(error.error, editroom_editor::EditorError::Media(_)),
        "{error:?}"
    );
    assert!(error.request.contains("clip1.mp4"), "{}", error.request);
    assert!(editor.library()[0].thumb.is_none());

    editor.request_thumbnail(added[0], 480);
    assert_eq!(
        editor.pending_jobs(),
        0,
        "the same request is not tried again"
    );
    editor.request_thumbnail(added[0], 300);
    assert_eq!(editor.pending_jobs(), 1, "another request is");
    wait_for_jobs(&mut editor, WAIT);
    assert!(editor.last_job_error().is_some());
}

#[test]
fn the_still_frame_follows_the_latest_request() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    wait_for_jobs(&mut editor, WAIT);
    assert!(editor.frame().is_none());
    editor.request_frame(100.0);
    assert!(editor.frame().is_none());
    assert_eq!(
        editor.pending_jobs(),
        0,
        "nothing under the time: nothing to decode"
    );

    let third = clips_of_kind(&editor, ClipKind::Video)[2];
    editor.request_frame(1.0);
    editor.request_frame(9.0);
    editor.request_frame(9.5);
    wait_for_jobs(&mut editor, WAIT);
    let frame = editor.frame().expect("a frame");
    assert_eq!(frame.t, 9.5, "only the newest request is honoured");
    assert_eq!(frame.clip, Some(third));
    assert_eq!(
        (frame.image.width, frame.image.height),
        (320, 180),
        "full size"
    );

    // A burst while a frame decodes: the last one wins again.
    editor.request_frame(0.5);
    editor.request_frame(1.5);
    editor.request_frame(2.5);
    wait_for_jobs(&mut editor, WAIT);
    assert_eq!(editor.frame().expect("a frame").t, 2.5);

    // The frame stays until the next arrives; with no clip under the time
    // it is cleared at once.
    editor.request_frame(16.0);
    assert!(editor.frame().is_none(), "only the voice plays there");
    editor.request_frame(2.5);
    wait_for_jobs(&mut editor, WAIT);
    assert!(editor.frame().is_some());

    // An edit that takes the clip away is reflected without a new request.
    let first = first_video_clip(&editor);
    editor.delete(&[first], false).expect("delete");
    assert!(editor.frame().is_some(), "until the caches are polled");
    assert_eq!(editor.poll_jobs(), 0, "the frame was asked for again");
    wait_for_jobs(&mut editor, WAIT);
    assert!(editor.frame().is_none(), "nothing plays at 2.5 any more");
}

#[test]
fn dropping_the_editor_takes_no_longer_than_the_shutdown_budget() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    for clip in clips_of_kind(&editor, ClipKind::Video) {
        editor.request_filmstrip(clip, 60, 120);
    }
    editor.request_frame(1.0);
    let started = Instant::now();
    drop(editor);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "drop took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_thumbnail_asked_for_smaller_first_is_replaced_by_a_wider_request() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let asset = editor.project().assets[0].id;
    // Replace the import's 480 px request while it is still queued.
    editor.request_thumbnail(asset, 120);
    wait_for_jobs(&mut editor, WAIT);
    let small = editor.library()[0].thumb.clone().expect("a poster");
    assert_eq!(small.width, 120, "the smaller request won");

    editor.request_thumbnail(asset, 320);
    assert_eq!(
        editor.pending_jobs(),
        1,
        "the wider poster is not served by the small cached one"
    );
    wait_for_jobs(&mut editor, WAIT);
    let wide = editor.library()[0].thumb.clone().expect("a poster");
    assert_eq!(wide.width, 320, "the wider poster replaced the small one");

    // A request narrower than what is cached is answered from the cache.
    editor.request_thumbnail(asset, 200);
    assert_eq!(editor.pending_jobs(), 0);
    assert_eq!(
        editor.library()[0].thumb.clone().expect("poster").width,
        320
    );
}

#[test]
fn requesting_other_waveform_peaks_replaces_the_cached_waveform() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let clip = first_video_clip(&editor);
    editor.request_waveform(clip, 50);
    wait_for_jobs(&mut editor, WAIT);
    assert_eq!(
        editor
            .clip_visuals(clip)
            .waveform
            .expect("wave")
            .peaks_per_second,
        50
    );

    editor.request_waveform(clip, 25);
    assert_eq!(
        editor.pending_jobs(),
        1,
        "a different peaks_per_second is a different waveform"
    );
    wait_for_jobs(&mut editor, WAIT);
    let wave = editor.clip_visuals(clip).waveform.expect("wave");
    assert_eq!(wave.peaks_per_second, 25);
    let expected = (editor.project().clip(clip).expect("clip").duration * 25.0) as usize;
    assert!(
        (expected..=expected + 2).contains(&wave.max.len()),
        "{} buckets for {expected} expected",
        wave.max.len()
    );

    // Asking for the cached resolution again schedules nothing.
    editor.request_waveform(clip, 25);
    assert_eq!(editor.pending_jobs(), 0);
}

#[test]
fn a_later_success_of_the_same_kind_clears_the_last_job_error() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("clear-error");
    let gone = dir.join("gone.mp4");
    let keep = dir.join("keep.mp4");
    std::fs::copy(&fixtures.clip1, &gone).expect("copy");
    std::fs::copy(&fixtures.clip2, &keep).expect("copy");
    let mut editor = Editor::empty();
    let added = editor.import(std::slice::from_ref(&gone)).added;
    assert_eq!(added.len(), 1);
    std::fs::remove_file(&gone).expect("file goes away before the poster");
    wait_for_jobs(&mut editor, WAIT);
    assert!(
        editor.last_job_error().is_some(),
        "the missing poster is reported"
    );

    let second = editor.import(std::slice::from_ref(&keep)).added;
    assert_eq!(second.len(), 1);
    wait_for_jobs(&mut editor, WAIT);
    assert!(editor.library()[1].asset.id == second[0]);
    assert!(
        editor.library()[1].thumb.is_some(),
        "the second poster arrived"
    );
    assert!(
        editor.last_job_error().is_none(),
        "a later success of the same kind clears the stale error"
    );
}

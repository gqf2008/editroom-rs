//! Export jobs: background export with monotonic progress and a probed
//! result, one at a time, cancellation, and drop.

mod common;

use std::time::{Duration, Instant};

use common::{case_dir, fixtures, small_editor};
use editroom_editor::{Editor, EditorError};
use editroom_export::{ExportError, Strategy, ffprobe, locate_ffmpeg};

/// Generous: the fixtures are 320×180, but the machine may be busy.
const LIMIT: Duration = Duration::from_secs(180);

fn clips() -> Vec<std::path::PathBuf> {
    let fixtures = fixtures().expect("ffmpeg: the test needs fixtures");
    vec![
        fixtures.clip1.clone(),
        fixtures.clip2.clone(),
        fixtures.clip3.clone(),
    ]
}

#[test]
fn export_reports_monotonic_progress_and_a_probed_result() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    // Two clips: 8 s on V1/A1 at 320×180.
    let mut editor = small_editor(&clips()[..2], 1);
    let out = case_dir("export-ok").join("out.mp4");
    let job = editor.start_export(out.clone()).expect("start");
    assert_eq!(job.output(), out.as_path());
    assert!(Editor::active_export(&editor).is_some());
    assert!(!job.is_cancelled());

    let started = Instant::now();
    let mut last = 0.0_f64;
    loop {
        let progress = job.progress();
        assert!(
            progress >= last,
            "progress went backwards: {last} → {progress}"
        );
        assert!((0.0..=1.0).contains(&progress), "progress {progress}");
        last = progress;
        if job.is_finished() {
            break;
        }
        assert!(
            started.elapsed() < LIMIT,
            "export did not finish in {LIMIT:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let report = job.wait().expect("the export succeeded");
    assert_eq!(job.progress(), 1.0);
    assert!(job.is_finished());
    assert!(report.elapsed > Duration::ZERO);
    assert!(!report.command.is_empty());
    match &report.strategy {
        Strategy::Reencode { video_encoder } => assert!(!video_encoder.is_empty()),
        Strategy::StreamCopy => panic!("two clips have to be re-encoded"),
    }

    let summary = report.output.as_ref().expect("the output was probed");
    let video = summary
        .streams
        .iter()
        .find(|stream| stream.kind == "video")
        .expect("a video stream");
    assert_eq!(video.codec, "h264");
    assert_eq!((video.width, video.height), (Some(320), Some(180)));
    assert!(
        (video.fps.unwrap_or(0.0) - 30.0).abs() < 0.5,
        "{:?}",
        video.fps
    );
    let audio = summary
        .streams
        .iter()
        .find(|stream| stream.kind == "audio")
        .expect("an audio stream");
    assert_eq!(
        (audio.sample_rate, audio.channels),
        (Some(48000), Some(2)),
        "the exporter mixes to 48 kHz stereo"
    );
    assert!(
        (summary.duration - 8.0).abs() < 0.3,
        "the output is the timeline, {}s",
        summary.duration
    );

    // The exporter's own probe agrees with ours.
    let ffmpeg = locate_ffmpeg().expect("ffmpeg");
    let probed = ffprobe(&out, &ffmpeg).expect("ffprobe of the output");
    assert!((probed.duration - summary.duration).abs() < 1e-6);

    // The finished export frees the slot for the next one.
    let job2 = editor
        .start_export(out.with_file_name("again.mp4"))
        .expect("a new export after the first is done");
    let report2 = job2.wait().expect("second export");
    assert!(report2.output.is_some());
}

#[test]
fn a_second_export_while_one_runs_is_busy() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    // Repeated twice: 28 s, long enough that the first is certainly running.
    let mut editor = small_editor(&clips(), 2);
    let dir = case_dir("export-busy");
    let job = editor.start_export(dir.join("first.mp4")).expect("start");
    let error = editor
        .start_export(dir.join("second.mp4"))
        .expect_err("only one export at a time");
    assert!(matches!(error, EditorError::Busy(_)), "{error}");
    assert!(
        !dir.join("second.mp4").exists(),
        "the refused export wrote nothing"
    );

    job.wait().expect("the first one still finishes");
    let next = editor
        .start_export(dir.join("second.mp4"))
        .expect("the slot is free again");
    next.cancel();
    let _ = next.wait();
}

#[test]
fn cancelling_stops_the_export_and_removes_the_partial_file() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = small_editor(&clips(), 2);
    let out = case_dir("export-cancel").join("out.mp4");
    let job = editor.start_export(out.clone()).expect("start");
    job.cancel();
    assert!(job.is_cancelled());
    let error = job.wait().expect_err("a cancelled export has no report");
    assert!(
        matches!(error, EditorError::Export(ExportError::Cancelled)),
        "{error}"
    );
    assert!(!out.exists(), "the partial file is removed");
    assert!(job.progress() < 1.0);
    assert!(job.is_finished());
}

#[test]
fn dropping_the_editor_cancels_the_export_it_started() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let out = case_dir("export-drop").join("out.mp4");
    let job = {
        let mut editor = small_editor(&clips(), 2);
        editor.start_export(out.clone()).expect("start")
    }; // the editor goes here
    let error = job
        .wait()
        .expect_err("the export was cancelled with its editor");
    assert!(
        matches!(error, EditorError::Export(ExportError::Cancelled)),
        "{error}"
    );
    assert!(!out.exists());
}

#[test]
fn an_empty_timeline_fails_in_the_result_not_when_starting() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = Editor::empty();
    let out = case_dir("export-empty").join("out.mp4");
    let job = editor.start_export(out.clone()).expect("the job starts");
    let error = job.wait().expect_err("nothing to export");
    assert!(
        matches!(error, EditorError::Export(ExportError::Unsupported(_))),
        "{error}"
    );
    assert!(!out.exists());
}

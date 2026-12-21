//! Cancellation of in-flight analysis children (issue 15): a long-running
//! fake whisper / tagger CLI is started, the shared [`CancelToken`] fires,
//! and the call must return within a couple of seconds with the whole child
//! process group gone (no leftover `sleep` grandchild, no zombie).
//!
//! The fake CLIs write their own PID and a background `sleep` grandchild's
//! PID into a file and then block far longer than the test budget (60 s), so
//! a test that waited for the timeout would fail the elapsed-time assertion
//! (the configured timeout is 300 s, never reached). Everything is created
//! under the target dir via `common::scratch` and removed at the end.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{scratch, shell_script};
use editroom_analysis::{
    CancelToken, CliFlavor, ExternalCmdTagger, Outcome, TagRequest, TagStore, Tagger,
    TranscriptRequest, TranscriptStore, WhisperCli, WhisperCliConfig,
};

/// A fake CLI that records its own PID and a blocking grandchild's PID, then
/// blocks for a minute (never finishes inside the test).
fn blocking_cli(path: &Path, pid_file: &Path) -> PathBuf {
    let body = format!(
        "echo $$ > \"{pid}\"\nsleep 60 &\necho $! >> \"{pid}\"\nwait\n",
        pid = pid_file.display()
    );
    shell_script(path, &body)
}

fn written_pids(pid_file: &Path) -> Vec<u32> {
    std::fs::read_to_string(pid_file)
        .map(|text| {
            text.lines()
                .filter_map(|line| line.trim().parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Waits up to `budget` for the fake CLI to have written both PIDs.
fn wait_for_pids(pid_file: &Path, budget: Duration) -> Vec<u32> {
    let started = Instant::now();
    loop {
        let pids = written_pids(pid_file);
        if pids.len() >= 2 {
            return pids;
        }
        assert!(
            started.elapsed() < budget,
            "the fake CLI did not start within {budget:?} (pids: {pids:?})"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether a PID is still alive (`kill -0` exits 0). A reaped process fails
/// with ESRCH; a zombie (not yet reaped) still answers `kill -0`, so the
/// poll below doubles as the "no zombie" check.
fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Asserts every PID is gone within `budget` (the process group kill leaves
/// no grandchild behind; the killed child is reaped by `run_command`).
fn assert_pids_gone(pids: &[u32], budget: Duration) {
    let started = Instant::now();
    loop {
        let alive: Vec<u32> = pids.iter().copied().filter(|pid| pid_alive(*pid)).collect();
        if alive.is_empty() {
            return;
        }
        assert!(
            started.elapsed() < budget,
            "processes {alive:?} still alive {budget:?} after cancel"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn whisper_config(dir: &Path, script: &Path) -> WhisperCliConfig {
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    WhisperCliConfig {
        program: Some(script.to_path_buf()),
        model: Some(model),
        flavor: Some(CliFlavor::WhisperCpp),
        args: None,
        language: Some("en".into()),
        timeout: Duration::from_secs(300),
        word_timestamps: true,
    }
}

#[test]
fn cancelling_a_running_whisper_cli_returns_quickly_and_kills_its_process_group() {
    let dir = scratch("cancel-whisper");
    let media = dir.join("voice.wav");
    std::fs::write(&media, b"fake wav").expect("media");
    let pid_file = dir.join("pids");
    let script = blocking_cli(&dir.join("slow-whisper"), &pid_file);
    let provider = WhisperCli::new(whisper_config(&dir, &script));
    let store = TranscriptStore::new(dir.join("cache"));
    let request = TranscriptRequest::new(&media);
    let cancel = CancelToken::new();

    let worker_cancel = cancel.clone();
    let worker = std::thread::spawn(move || {
        let started = Instant::now();
        let outcome = store.transcribe_with_cancel(&provider, &request, &worker_cancel);
        (outcome, started.elapsed())
    });

    let pids = wait_for_pids(&pid_file, Duration::from_secs(10));
    let cancelled_at = Instant::now();
    cancel.cancel();
    let (outcome, _) = worker.join().expect("worker thread");
    let after_cancel = cancelled_at.elapsed();
    match outcome {
        Outcome::Failed { error, .. } => {
            assert!(error.contains("cancelled"), "error says cancelled: {error}");
        }
        other => panic!("expected a cancelled (Failed) outcome, got {other:?}"),
    }
    assert!(
        after_cancel < Duration::from_secs(5),
        "the cancelled whisper call returned in {after_cancel:?}, not within seconds \
         (a 300 s timeout would never come back in time)"
    );
    assert_pids_gone(&pids, Duration::from_secs(5));

    // Nothing was cached for the cancelled call: a later run starts fresh.
    let fresh = TranscriptStore::new(dir.join("cache"));
    let fresh_provider = WhisperCli::new(whisper_config(&dir, &script));
    assert!(
        fresh
            .cached(&fresh_provider, &TranscriptRequest::new(&media))
            .is_none(),
        "a cancelled transcription must not write a cache entry"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancelling_a_running_tagger_command_returns_quickly_and_kills_its_process_group() {
    let dir = scratch("cancel-tagger");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"fake video").expect("media");
    let pid_file = dir.join("pids");
    let script = blocking_cli(&dir.join("slow-tagger"), &pid_file);
    let tagger = ExternalCmdTagger::command_with_args(
        &script,
        vec!["--input".to_owned(), "{input}".to_owned()],
        Duration::from_secs(300),
    );
    assert!(tagger.available(), "{:?}", tagger.status());
    let store = TagStore::new(dir.join("cache"));
    let request = TagRequest::new(&media);
    let cancel = CancelToken::new();

    let worker_cancel = cancel.clone();
    let worker =
        std::thread::spawn(move || store.tag_with_cancel(&tagger, &request, &worker_cancel));

    let pids = wait_for_pids(&pid_file, Duration::from_secs(10));
    let cancelled_at = Instant::now();
    cancel.cancel();
    let outcome = worker.join().expect("worker thread");
    let after_cancel = cancelled_at.elapsed();
    match outcome {
        Outcome::Failed { error, .. } => {
            assert!(error.contains("cancelled"), "error says cancelled: {error}");
        }
        other => panic!("expected a cancelled (Failed) outcome, got {other:?}"),
    }
    assert!(
        after_cancel < Duration::from_secs(5),
        "the cancelled tagger call returned in {after_cancel:?}, not within seconds"
    );
    assert_pids_gone(&pids, Duration::from_secs(5));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancel_stops_the_child_before_a_tagger_call_starts() {
    let dir = scratch("cancel-before-start");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"fake video").expect("media");
    let counter = dir.join("calls.log");
    let script = dir.join("fake-tagger");
    let body = format!(
        "printf '%s\\n' started >> \"{}\"\nprintf '{{\"tags\":[]}}'\n",
        counter.display()
    );
    let script = shell_script(&script, &body);
    let tagger = ExternalCmdTagger::command_with_args(&script, Vec::new(), Duration::from_secs(30));
    let store = TagStore::new(dir.join("cache"));
    let cancel = CancelToken::new();
    cancel.cancel();
    let outcome = store.tag_with_cancel(&tagger, &TagRequest::new(&media), &cancel);
    match outcome {
        Outcome::Failed { error, .. } => {
            assert!(error.contains("cancelled"), "error says cancelled: {error}");
        }
        other => panic!("expected a cancelled (Failed) outcome, got {other:?}"),
    }
    assert!(
        !counter.exists(),
        "an already-cancelled token must not spawn the tagger"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

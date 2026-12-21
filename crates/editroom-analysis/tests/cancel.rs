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

use std::path::Path;
use std::time::{Duration, Instant};

use common::{assert_pids_gone, blocking_cli, scratch, shell_script, wait_for_pids};
use editroom_analysis::{
    AnalysisError, CancelToken, CliFlavor, ExternalCmdTagger, Outcome, TagRequest, TagStore,
    Tagger, TranscriptRequest, TranscriptStore, WhisperCli, WhisperCliConfig,
};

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

/// A loopback tagger endpoint that reads the request, signals the test and
/// then stays silent and open (a stalled endpoint): the read loop must see
/// the cancel token through its 50 ms read-timeout polls instead of waiting
/// out the 120 s tagger timeout. The server never closes the connection
/// before the client does, so the client cannot see an early EOF that would
/// turn the result into a provider error.
#[test]
fn cancelling_a_stalled_http_tagger_returns_cancelled_within_seconds() {
    use std::io::Read;
    use std::net::TcpListener;

    let dir = scratch("cancel-http-tagger");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"fake video").expect("media");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let (request_tx, request_rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        // Consume the request head, then signal: from here on the client is
        // waiting for a response with only its 50 ms read-timeout polls.
        let mut request = Vec::new();
        let mut buf = [0_u8; 512];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            match stream.read(&mut buf) {
                Ok(0) => return,
                Ok(read) => request.extend_from_slice(&buf[..read]),
                Err(_) => return,
            }
        }
        let _ = request_tx.send(());
        // Hold the connection open and send nothing until the client closes
        // it (after its cancel) or the bounded read times out.
        let mut sink = [0_u8; 64];
        loop {
            match stream.read(&mut sink) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });
    let tagger = ExternalCmdTagger::http(format!("http://{addr}/tag"));
    assert!(tagger.available(), "{:?}", tagger.status());
    let request = TagRequest::new(&media);
    let cancel = CancelToken::new();
    let worker_cancel = cancel.clone();
    let worker = std::thread::spawn(move || tagger.tag_with_cancel(&request, &worker_cancel));
    request_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the HTTP tagger sent its request to the loopback endpoint");
    // Let the client sit in the 50 ms read-timeout poll loop at least twice
    // before cancelling, so the cancel is observed through that branch and
    // not before the first read.
    std::thread::sleep(Duration::from_millis(120));
    let cancelled_at = Instant::now();
    cancel.cancel();
    let result = worker.join().expect("worker thread");
    let after_cancel = cancelled_at.elapsed();
    assert!(
        matches!(result, Err(AnalysisError::Cancelled)),
        "a cancelled HTTP tagger call returns Cancelled, got {result:?}"
    );
    assert!(
        after_cancel < Duration::from_secs(5),
        "the cancelled HTTP tagger call returned in {after_cancel:?}, not within seconds \
         (the tagger timeout is 120 s)"
    );
    server.join().expect("server thread");
    let _ = std::fs::remove_dir_all(&dir);
}

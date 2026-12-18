//! End-to-end tests of the optional content tagger: a fake command that
//! prints JSON tags (cached, invalidated on change, failing, timing out), a
//! loopback HTTP endpoint, and discovery/unavailable handling. No model is
//! loaded and nothing leaves the machine.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use common::{call_count, scratch, shell_script};
use editroom_analysis::{
    AnalysisError, ExternalCmdTagger, Outcome, TagRequest, TagStore, Tagger, TaggerBackend,
    parse_tags_json,
};

const TAGS_JSON: &str = r#"{"tags":[{"name":"swimming pool","confidence":0.9,"times":[0.25,0.75],"kind":"scene"},{"name":"dog","confidence":0.6,"times":[0.5],"kind":"object","source":"clip-model"}]}"#;

fn fake_tagger(dir: &std::path::Path, counter: &std::path::Path) -> std::path::PathBuf {
    let script = dir.join("fake-tagger");
    let body = format!(
        "printf '%s\\n' \"$*\" >> \"{}\"\nprintf '%s' '{}'\n",
        counter.display(),
        TAGS_JSON
    );
    shell_script(&script, &body)
}

#[test]
fn command_tagger_tags_caches_and_invalidates() {
    let dir = scratch("tagger-cache");
    let counter = dir.join("calls.txt");
    let script = fake_tagger(&dir, &counter);
    let media = dir.join("pool.mp4");
    std::fs::write(&media, b"fake video").expect("media");
    let tagger = ExternalCmdTagger::command(&script);
    assert!(tagger.available(), "{:?}", tagger.status());
    assert!(matches!(
        tagger.backend(),
        Some(TaggerBackend::Command { .. })
    ));
    let store = TagStore::new(dir.join("cache"));
    let request = TagRequest::new(&media).duration(2.0).frames(4);

    let first = store.tag(&tagger, &request);
    let Outcome::Ready(tags) = first else {
        panic!("expected Ready, got {first:?}");
    };
    assert_eq!(tags.tags.len(), 2);
    assert!(tags.shows("pool", false), "alias match");
    assert!(tags.shows("dog", false));
    let pool = tags.matching("pool");
    assert_eq!(pool[0].confidence, 0.9);
    assert_eq!(pool[0].times, vec![0.25, 0.75]);
    let args = std::fs::read_to_string(&counter).expect("counter");
    assert!(args.contains(&media.display().to_string()), "{args}");
    assert!(args.contains("--duration 2.000"), "{args}");
    assert!(args.contains("--times 0.25,0.75,1.25,1.75"), "{args}");
    assert!(args.contains("--frames 4"), "{args}");
    assert_eq!(call_count(&counter), 1);

    let second = store.tag(&tagger, &request);
    let Outcome::Ready(again) = second else {
        panic!("expected cached Ready, got {second:?}");
    };
    assert_eq!(again, tags);
    assert_eq!(call_count(&counter), 1);
    assert!(store.cached(&tagger, &request).is_some());

    // A changed file invalidates the cache entry.
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&media, b"fake video, replaced with different bytes").expect("media");
    let third = store.tag(&tagger, &request);
    assert!(matches!(third, Outcome::Ready(_)));
    assert_eq!(call_count(&counter), 2);
}

#[test]
fn command_tagger_failure_and_timeout_are_reported() {
    let dir = scratch("tagger-failure");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"video").expect("media");
    let failing = dir.join("failing-tagger");
    shell_script(&failing, "echo 'weights missing' >&2\nexit 3");
    let tagger = ExternalCmdTagger::command(&failing);
    let error = tagger.tag(&TagRequest::new(&media)).expect_err("fails");
    match &error {
        AnalysisError::Provider { message, .. } => {
            assert!(message.contains('3'), "{message}");
            assert!(message.contains("weights missing"), "{message}");
        }
        other => panic!("expected Provider error, got {other:?}"),
    }
    let store = TagStore::new(dir.join("cache"));
    let outcome = store.tag(&tagger, &TagRequest::new(&media));
    assert!(outcome.is_failed());
    assert!(outcome.reason().unwrap().contains("weights missing"));

    let slow = dir.join("slow-tagger");
    shell_script(&slow, "exec sleep 10");
    let tagger = ExternalCmdTagger::command_with_args(
        &slow,
        vec!["{input}".to_owned()],
        Duration::from_millis(150),
    );
    let started = std::time::Instant::now();
    let error = tagger.tag(&TagRequest::new(&media)).expect_err("timeout");
    assert!(matches!(error, AnalysisError::Timeout { .. }), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let read = stream.read(&mut chunk).expect("read request");
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&buffer);
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| {
                    let lower = line.to_lowercase();
                    lower
                        .strip_prefix("content-length:")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if body.len() >= length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buffer).into_owned()
}

fn serve_once(response: String) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("local address");
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let request = read_http_request(&mut stream);
        stream
            .write_all(response.as_bytes())
            .expect("write response");
        let _ = stream.flush();
        request
    });
    (format!("http://{address}/tag"), handle)
}

#[test]
fn http_tagger_posts_json_and_parses_the_response() {
    let dir = scratch("tagger-http");
    let media = dir.join("beach.mp4");
    std::fs::write(&media, b"video").expect("media");
    let body = TAGS_JSON;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let (url, handle) = serve_once(response);
    let tagger = ExternalCmdTagger::http(&url);
    assert!(tagger.available(), "{:?}", tagger.status());
    let request = TagRequest::new(&media)
        .duration(1.0)
        .frames(2)
        .times(vec![0.4]);
    let tags = tagger.tag(&request).expect("http tag");
    assert!(tags.shows("pool", false));
    let received = handle.join().expect("server thread");
    assert!(received.starts_with("POST /tag HTTP/1.1"), "{received}");
    assert!(received.contains("Content-Type: application/json"));
    assert!(received.contains(&media.display().to_string()));
    assert!(received.contains("\"times\":[0.4]"));
}

#[test]
fn http_tagger_supports_chunked_responses_and_reports_errors() {
    let dir = scratch("tagger-http-errors");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"video").expect("media");
    let chunk = TAGS_JSON;
    let chunked = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
        chunk.len(),
        chunk
    );
    let (url, handle) = serve_once(chunked);
    let tags = ExternalCmdTagger::http(url)
        .tag(&TagRequest::new(&media))
        .expect("chunked response");
    assert_eq!(tags.tags.len(), 2);
    let _ = handle.join();

    let error_body = "{\"error\":\"out of memory\"}";
    let failing = format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        error_body.len(),
        error_body
    );
    let (url, handle) = serve_once(failing);
    let error = ExternalCmdTagger::http(url)
        .tag(&TagRequest::new(&media))
        .expect_err("500 must fail");
    match &error {
        AnalysisError::Provider { message, .. } => {
            assert!(message.contains("HTTP 500"), "{message}");
            assert!(message.contains("out of memory"), "{message}");
        }
        other => panic!("expected Provider error, got {other:?}"),
    }
    let _ = handle.join();

    let error = ExternalCmdTagger::http("https://example.invalid/tag")
        .tag(&TagRequest::new(&media))
        .expect_err("https is unsupported");
    assert!(matches!(error, AnalysisError::InvalidInput(_)));
}

#[test]
fn discovery_reports_unavailable_with_a_reason_when_no_tagger_exists() {
    let dir = scratch("tagger-discover");
    let empty = common::fresh_subdir(&dir, "empty");
    let tagger = ExternalCmdTagger::discover_in(&[empty]);
    let status = tagger.status();
    assert!(!status.available);
    assert!(status.reason.unwrap().contains("no local tagger"));
    let error = tagger
        .tag(&TagRequest::new(dir.join("whatever.mp4")))
        .expect_err("unavailable");
    assert!(matches!(error, AnalysisError::Unavailable(_)));

    let with_tagger = common::fresh_subdir(&dir, "present");
    shell_script(&with_tagger.join("editroom-tagger"), "exit 0");
    let tagger = ExternalCmdTagger::discover_in(&[with_tagger]);
    assert!(tagger.available(), "{:?}", tagger.status());
    assert!(matches!(
        tagger.backend(),
        Some(TaggerBackend::Command { .. })
    ));
}

#[test]
fn parse_tags_json_handles_bad_payloads() {
    assert!(parse_tags_json("{", "p", "v").is_err());
    assert!(parse_tags_json("{\"something\": 1}", "p", "v").is_err());
    let empty = parse_tags_json("{\"tags\":[]}", "p", "v").expect("empty list");
    assert!(empty.tags.is_empty());
}

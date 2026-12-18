//! Shared helpers for the editroom-mcp integration tests: a scratch folder
//! on the external target disk, a tiny raw HTTP client and test media made
//! by the machine's ffmpeg.

#![allow(dead_code)]

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A fresh scratch folder for one test, never in the checkout.
pub fn scratch_dir(name: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("editroom-mcp-target"));
    let dir = base.join("editroom-mcp-tests").join(format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

pub struct HttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

impl HttpResponse {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("response body is not JSON ({error}): {:?}", self.body))
    }
}

/// Sends one HTTP/1.1 request on a fresh connection and reads the reply.
/// `headers` are sent exactly as given (no Host is added implicitly).
pub fn raw_request(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to test server");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout");
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        request.push_str(name);
        request.push_str(": ");
        request.push_str(value);
        request.push_str("\r\n");
    }
    if let Some(body) = body {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .expect("write request head");
    if let Some(body) = body {
        stream.write_all(body).expect("write request body");
    }
    stream.flush().expect("flush request");
    let mut buffer = Vec::new();
    stream.read_to_end(&mut buffer).expect("read response");
    parse_response(&buffer)
}

/// Sends raw bytes verbatim (for malformed-request tests).
pub fn raw_bytes(port: u16, bytes: &[u8]) -> HttpResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to test server");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout");
    let _ = stream.write_all(bytes);
    let _ = stream.flush();
    let mut buffer = Vec::new();
    let _ = stream.read_to_end(&mut buffer);
    parse_response(&buffer)
}

pub fn parse_response(buffer: &[u8]) -> HttpResponse {
    let text = String::from_utf8_lossy(buffer);
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return HttpResponse {
            status: 0,
            headers: HashMap::new(),
            body: text.into_owned(),
        };
    };
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    HttpResponse {
        status,
        headers,
        body: body.to_owned(),
    }
}

pub fn loopback_headers(port: u16) -> Vec<(String, String)> {
    vec![
        ("Host".to_owned(), format!("127.0.0.1:{port}")),
        ("Content-Type".to_owned(), "application/json".to_owned()),
        (
            "Accept".to_owned(),
            "application/json, text/event-stream".to_owned(),
        ),
    ]
}

/// POSTs a JSON-RPC message to `/mcp` with a loopback Host.
pub fn post_rpc(port: u16, session: Option<&str>, message: &Value) -> HttpResponse {
    let mut headers = loopback_headers(port);
    if let Some(session) = session {
        headers.push(("Mcp-Session-Id".to_owned(), session.to_owned()));
    }
    let body = serde_json::to_vec(message).expect("serialize request");
    raw_request(port, "POST", "/mcp", &headers, Some(&body))
}

/// Performs the initialize handshake and returns the session id header.
pub fn initialize(port: u16) -> String {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "editroom-mcp-tests", "version": "1"}
        }
    });
    let response = post_rpc(port, None, &request);
    assert_eq!(response.status, 200, "initialize status");
    let session = response
        .headers
        .get("mcp-session-id")
        .cloned()
        .expect("initialize returns Mcp-Session-Id");
    let body = response.json();
    assert_eq!(body["result"]["serverInfo"]["name"], json!("editroom"));
    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let accepted = post_rpc(port, Some(&session), &initialized);
    assert_eq!(
        accepted.status, 202,
        "notifications/initialized is accepted"
    );
    assert!(accepted.body.is_empty(), "a notification gets no body");
    session
}

pub struct ToolReply {
    pub is_error: bool,
    pub text: String,
    pub payload: Value,
    pub status: u16,
    pub body: Value,
}

impl ToolReply {
    /// Asserts the tool succeeded and returns its JSON payload.
    pub fn ok(&self) -> &Value {
        assert!(!self.is_error, "tool failed unexpectedly: {}", self.text);
        &self.payload
    }

    /// Asserts the tool failed with `isError: true` and returns its message.
    pub fn err(&self) -> &str {
        assert!(self.is_error, "expected a tool error, got: {}", self.text);
        &self.text
    }
}

/// Calls one tool with an explicit request id.
pub fn call_tool_with_id(
    port: u16,
    session: &mut Option<String>,
    name: &str,
    args: Value,
    id: u64,
) -> ToolReply {
    let request = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": name, "arguments": args},
    });
    let response = post_rpc(port, session.as_deref(), &request);
    if let Some(new_session) = response.headers.get("mcp-session-id") {
        *session = Some(new_session.clone());
    }
    let body = response.json();
    if let Some(error) = body.get("error") {
        return ToolReply {
            is_error: true,
            text: error["message"].as_str().unwrap_or("").to_owned(),
            payload: Value::Null,
            status: response.status,
            body,
        };
    }
    let result = body
        .get("result")
        .unwrap_or_else(|| panic!("tools/call reply has no result: {}", response.body));
    let is_error = result["isError"].as_bool().unwrap_or(false);
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let payload = if is_error {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::Null)
    };
    ToolReply {
        is_error,
        text,
        payload,
        status: response.status,
        body,
    }
}

pub fn call_tool(port: u16, session: &mut Option<String>, name: &str, args: Value) -> ToolReply {
    call_tool_with_id(
        port,
        session,
        name,
        args,
        NEXT.fetch_add(1, Ordering::SeqCst),
    )
}

/// Locates ffmpeg the same way editroom-export does.
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(bin) = std::env::var_os("FFMPEG_BIN") {
        let path = PathBuf::from(bin);
        if path.is_file() {
            return Some(path);
        }
    }
    [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
}

/// Makes a tiny 320×180 30 fps clip with sound (2 s) with the machine's
/// ffmpeg; the test skips itself when there is none.
pub fn make_test_clip(ffmpeg: &Path, dir: &Path) -> PathBuf {
    let out = dir.join("clip.mp4");
    if out.is_file() {
        return out;
    }
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=30:decimals=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "30",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-movflags",
            "+faststart",
        ])
        .arg(&out)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg failed to make the test clip");
    out
}

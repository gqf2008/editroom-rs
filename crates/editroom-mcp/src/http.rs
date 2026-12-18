//! A minimal HTTP/1.1 server for MCP Streamable HTTP: one request per
//! connection, plain JSON replies, bound to loopback by the caller.
//!
//! Security follows the original `MCP/MCPServer.swift`:
//! - `Host` must name this machine (`127.0.0.1`, `localhost` or `[::1]`,
//!   with an optional numeric port); anything else is `403 Forbidden`, so a
//!   DNS-rebinding page cannot reach the server by name.
//! - `Origin`, when present and non-empty, must be a loopback http(s) origin
//!   (`127.0.0.1` or `localhost`); a web page's origin is refused with 403.
//! - Only `/mcp` is served (404 elsewhere); only `POST` and `DELETE` are
//!   accepted (405 with `Allow: POST, DELETE` otherwise).
//! - Request head ≤ 16 KiB, at most 100 headers, body ≤ `max_body_bytes`
//!   (default 4 MiB); `Content-Length` is mandatory for `POST` (chunked
//!   bodies are refused with 501). Duplicate `Host`/`Content-Length` headers
//!   are rejected to avoid request-smuggling ambiguity.
//!
//! Nothing here writes to stdout: all logs go to stderr.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::protocol::{self, DispatchOutcome, ToolCallOutcome, error};
use crate::server::ServerCore;
use crate::worker::CallOutcome;

/// Largest request head (request line + headers + terminator).
pub(crate) const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Largest single header line.
const MAX_LINE_BYTES: usize = 8 * 1024;
/// Most header fields accepted in one request.
const MAX_HEADER_COUNT: usize = 100;

/// Whether a `Host` header names this machine (loopback only).
pub(crate) fn host_allowed(raw: &str) -> bool {
    let value = raw.trim();
    if value.is_empty() || value.contains(char::is_whitespace) {
        return false;
    }
    if let Some(rest) = value.strip_prefix('[') {
        let Some((inside, after)) = rest.split_once(']') else {
            return false;
        };
        if !inside.eq_ignore_ascii_case("::1") {
            return false;
        }
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
        }
        return true;
    }
    let host = if let Some((name, port)) = value.rsplit_once(':') {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        name
    } else {
        value
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost"
    )
}

/// Whether an `Origin` header is absent/empty or a loopback web origin.
/// Mirrors the original: only `127.0.0.1` and `localhost` as the URL host.
pub(crate) fn origin_allowed(raw: &str) -> bool {
    let value = raw.trim();
    if value.is_empty() {
        return true;
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains(char::is_whitespace) {
        return false;
    }
    let host = if let Some((name, port)) = authority.rsplit_once(':') {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        name
    } else {
        authority
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost"
    )
}

fn find_terminator(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Error",
    }
}

/// Writes one complete response with `Connection: close`.
fn write_response(
    stream: &mut TcpStream,
    status: u16,
    body: Option<&[u8]>,
    content_type: Option<&str>,
    extra: &[(&str, String)],
) {
    let payload = body.unwrap_or(&[]);
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        reason(status),
        payload.len()
    );
    if let Some(content_type) = content_type {
        head.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    for (name, value) in extra {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    if !payload.is_empty() {
        let _ = stream.write_all(payload);
    }
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

fn send_empty(stream: &mut TcpStream, status: u16, extra: &[(&str, String)]) {
    write_response(stream, status, None, None, extra);
}

fn send_json_value(stream: &mut TcpStream, status: u16, value: &Value, session: Option<&str>) {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    let mut extra: Vec<(&str, String)> = Vec::new();
    if let Some(session) = session {
        extra.push(("Mcp-Session-Id", session.to_owned()));
    }
    // The body is moved into the local buffer, so borrow it as a slice.
    write_response(
        stream,
        status,
        Some(&body),
        Some("application/json"),
        &extra,
    );
}

struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn header_values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .collect()
}

fn parse_head(head: &str) -> Result<Head, u16> {
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or(400u16)?;
    let parts: Vec<&str> = request_line.split(' ').collect();
    if parts.len() != 3 {
        return Err(400);
    }
    let (method, target, version) = (parts[0], parts[1], parts[2]);
    if !is_token(method) || target.is_empty() {
        return Err(400);
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(505);
    }
    if !target.starts_with('/') {
        return Err(400);
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(400);
        }
        if line.len() > MAX_LINE_BYTES {
            return Err(431);
        }
        if headers.len() >= MAX_HEADER_COUNT {
            return Err(431);
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(400);
        };
        if !is_token(name) {
            return Err(400);
        }
        let value = value.trim_matches([' ', '\t']);
        if value.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
            return Err(400);
        }
        headers.push((name.to_ascii_lowercase(), value.to_owned()));
    }
    Ok(Head {
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
    })
}

enum ReadFailure {
    Closed,
    Timeout,
}

/// Reads once with the request's shared deadline; each wait is bounded by
/// what is left of the total budget, so slow-trickle clients cannot stretch
/// one request out indefinitely.
fn read_some(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    deadline: Instant,
) -> Result<usize, ReadFailure> {
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(ReadFailure::Timeout);
        };
        if remaining.is_zero() {
            return Err(ReadFailure::Timeout);
        }
        let _ = stream.set_read_timeout(Some(remaining));
        match stream.read(buffer) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                return Err(ReadFailure::Timeout);
            }
            Err(_) => return Err(ReadFailure::Closed),
        }
    }
}

/// Serves one HTTP connection until the single request is answered (the
/// response always closes the connection). The request head and body share
/// one total deadline (`request_timeout`).
pub(crate) fn handle_connection(mut stream: TcpStream, core: &Arc<ServerCore>) {
    let deadline = Instant::now() + core.request_timeout;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nonblocking(false);

    // ---- Read the head ---------------------------------------------------
    let mut buffer: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(end) = find_terminator(&buffer) {
            break end;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            send_empty(&mut stream, 431, &[]);
            return;
        }
        match read_some(&mut stream, &mut chunk, deadline) {
            Ok(0) => return,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            Err(ReadFailure::Timeout) => {
                send_empty(&mut stream, 408, &[]);
                return;
            }
            Err(ReadFailure::Closed) => return,
        }
    };
    if head_end > MAX_HEADER_BYTES {
        send_empty(&mut stream, 431, &[]);
        return;
    }
    let head_text = match std::str::from_utf8(&buffer[..head_end - 4]) {
        Ok(text) => text,
        Err(_) => {
            send_empty(&mut stream, 400, &[]);
            return;
        }
    };
    let head = match parse_head(head_text) {
        Ok(head) => head,
        Err(status) => {
            eprintln!("editroom-mcp: rejected malformed HTTP request ({status})");
            send_empty(&mut stream, status, &[]);
            return;
        }
    };
    let headers = &head.headers;

    // ---- Security policy: Host and Origin first, like the original -------
    let host = header_value(headers, "host").unwrap_or("");
    let host_count = header_values(headers, "host").len();
    if host_count > 1 {
        // Ambiguous Host headers: refuse as a malformed request.
        send_empty(&mut stream, 400, &[]);
        return;
    }
    if !host_allowed(host) {
        eprintln!(
            "editroom-mcp: refused request with Host {:?}",
            host.chars().take(64).collect::<String>()
        );
        send_empty(&mut stream, 403, &[]);
        return;
    }
    let origins = header_values(headers, "origin");
    if origins.len() > 1 {
        // Ambiguous Origin headers: refuse as a malformed request.
        send_empty(&mut stream, 400, &[]);
        return;
    }
    if let Some(origin) = origins.first().copied()
        && !origin_allowed(origin)
    {
        eprintln!(
            "editroom-mcp: refused request with Origin {:?}",
            origin.chars().take(64).collect::<String>()
        );
        send_empty(&mut stream, 403, &[]);
        return;
    }

    // ---- Path and method --------------------------------------------------
    let path = head
        .target
        .split(['?', '#'])
        .next()
        .unwrap_or(head.target.as_str());
    if !(path == "/mcp" || path.starts_with("/mcp/")) {
        send_empty(&mut stream, 404, &[]);
        return;
    }
    match head.method.as_str() {
        "DELETE" => {
            if let Some(session) = header_value(headers, "mcp-session-id") {
                core.sessions.remove(session);
            }
            write_response(&mut stream, 200, None, None, &[]);
            return;
        }
        "POST" => {}
        _ => {
            send_empty(&mut stream, 405, &[("Allow", "POST, DELETE".to_owned())]);
            return;
        }
    }

    // ---- Body framing -----------------------------------------------------
    let transfer_encodings = header_values(headers, "transfer-encoding");
    if !transfer_encodings.is_empty() {
        if !header_values(headers, "content-length").is_empty() {
            // Both framings at once is a smuggling pattern: refuse.
            send_empty(&mut stream, 400, &[]);
            return;
        }
        if transfer_encodings
            .iter()
            .any(|value| !value.eq_ignore_ascii_case("identity"))
        {
            // Chunked bodies are not implemented; refuse rather than guess.
            send_empty(&mut stream, 501, &[]);
            return;
        }
    }
    let lengths = header_values(headers, "content-length");
    if lengths.len() > 1 {
        // Duplicate Content-Length headers are ambiguous (request smuggling):
        // refuse them whether the values match or not.
        send_empty(&mut stream, 400, &[]);
        return;
    }
    let content_length: usize = match lengths.first() {
        Some(raw) => {
            if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
                send_empty(&mut stream, 400, &[]);
                return;
            }
            match raw.parse::<usize>() {
                Ok(value) => value,
                Err(_) => {
                    send_empty(&mut stream, 400, &[]);
                    return;
                }
            }
        }
        None => 0,
    };
    if content_length > core.max_body_bytes {
        eprintln!(
            "editroom-mcp: refused request body of {content_length} bytes (limit {})",
            core.max_body_bytes
        );
        send_empty(&mut stream, 413, &[]);
        return;
    }
    let mut body: Vec<u8> = buffer[head_end..].to_vec();
    body.truncate(content_length);
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let mut tmp = vec![0u8; remaining.min(8192)];
        match read_some(&mut stream, &mut tmp, deadline) {
            Ok(0) => {
                send_empty(&mut stream, 400, &[]);
                return;
            }
            Ok(read) => body.extend_from_slice(&tmp[..read]),
            Err(ReadFailure::Timeout) => {
                send_empty(&mut stream, 408, &[]);
                return;
            }
            Err(ReadFailure::Closed) => return,
        }
    }

    // ---- JSON-RPC ---------------------------------------------------------
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            let reply = error(Value::Null, -32700, "Parse error");
            send_json_value(&mut stream, 400, &reply, None);
            eprintln!("editroom-mcp: 400 Parse error");
            return;
        }
    };
    let method = parsed
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let tool_name = parsed
        .get("params")
        .and_then(Value::as_object)
        .and_then(|params| params.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let client_session = header_value(headers, "mcp-session-id").map(str::to_owned);
    let busy_seconds = core.busy_timeout.as_secs().max(1);
    let mut call = |name: &str, args: Value| -> ToolCallOutcome {
        match core.worker.call(name, args, core.busy_timeout) {
            CallOutcome::Done(result) => ToolCallOutcome::Result(result),
            CallOutcome::Busy => ToolCallOutcome::Busy,
            CallOutcome::Stopped => ToolCallOutcome::Stopped,
        }
    };
    let outcome: DispatchOutcome = protocol::dispatch(
        &parsed,
        &core.registry,
        &core.sessions,
        client_session.as_deref(),
        busy_seconds,
        &mut call,
    );

    // Log to stderr only.
    match (method.as_str(), &tool_name) {
        ("initialize", _) => {
            let new_session = outcome.session.as_deref().unwrap_or("-");
            let who = outcome
                .session
                .as_deref()
                .and_then(|session| core.sessions.client_name(session))
                .unwrap_or_else(|| "Agent".to_owned());
            eprintln!("editroom-mcp: initialize by {who} -> session {new_session}");
        }
        ("tools/call", Some(name)) => {
            let failed = outcome
                .body
                .as_ref()
                .and_then(|body| body.pointer("/result/isError"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(error) = outcome.body.as_ref().and_then(|body| body.get("error")) {
                let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
                let message = error.get("message").and_then(Value::as_str).unwrap_or("");
                let short: String = message.chars().take(160).collect();
                eprintln!("editroom-mcp: tools/call {name} -> JSON-RPC error {code}: {short}");
            } else if failed {
                let text = outcome
                    .body
                    .as_ref()
                    .and_then(|body| body.pointer("/result/content/0/text"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("");
                let short: String = text.chars().take(160).collect();
                eprintln!("editroom-mcp: tools/call {name} -> error: {short}");
            } else {
                eprintln!("editroom-mcp: tools/call {name} -> ok");
            }
        }
        ("tools/call", None) => {
            eprintln!(
                "editroom-mcp: tools/call (missing name) -> {}",
                outcome.status
            );
        }
        (other, _) if !other.is_empty() => {
            eprintln!("editroom-mcp: {other} -> {}", outcome.status);
        }
        _ => {}
    }

    match &outcome.body {
        Some(value) => send_json_value(
            &mut stream,
            outcome.status,
            value,
            outcome.session.as_deref(),
        ),
        None => send_empty(
            &mut stream,
            outcome.status,
            &outcome
                .session
                .as_deref()
                .map(|session| ("Mcp-Session-Id", session.to_owned()))
                .into_iter()
                .collect::<Vec<_>>(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_allows_only_loopback_names_and_numeric_ports() {
        for good in [
            "127.0.0.1",
            "127.0.0.1:47920",
            "localhost",
            "LOCALHOST:8080",
            "[::1]",
            "[::1]:47920",
        ] {
            assert!(host_allowed(good), "host {good} should be allowed");
        }
        for bad in [
            "",
            "evil.example",
            "127.0.0.1.evil.example",
            "localhost@evil.example",
            "127.0.0.1:",
            "127.0.0.1:abc",
            "localhost :80",
            "0.0.0.0:47920",
            "[::2]:80",
            "[::1]x",
            "127.0.0.1:80:90",
        ] {
            assert!(!host_allowed(bad), "host {bad} should be refused");
        }
    }

    #[test]
    fn origin_allows_absent_loopback_and_refuses_web_pages() {
        for good in [
            "",
            "http://127.0.0.1",
            "http://127.0.0.1:3000",
            "https://localhost:9443",
            "http://LOCALHOST",
        ] {
            assert!(origin_allowed(good), "origin {good} should be allowed");
        }
        for bad in [
            "null",
            "http://evil.example",
            "https://127.0.0.1.evil.example",
            "http://localhost@evil.example",
            "file:///tmp/x.html",
            "chrome-extension://abcdef",
            "http://127.0.0.1:abc",
            "//127.0.0.1",
        ] {
            assert!(!origin_allowed(bad), "origin {bad} should be refused");
        }
    }

    #[test]
    fn head_parsing_rejects_bad_requests_and_normalises_headers() {
        let head =
            parse_head("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:47920\r\nX-Thing:  Value \r\n")
                .expect("valid head");
        assert_eq!(head.method, "POST");
        assert_eq!(head.target, "/mcp");
        assert_eq!(header_value(&head.headers, "host"), Some("127.0.0.1:47920"));
        assert_eq!(header_value(&head.headers, "x-thing"), Some("Value"));

        assert_eq!(
            parse_head("GET /mcp HTTP/2.0\r\nHost: x\r\n").err(),
            Some(505)
        );
        assert_eq!(parse_head("GET /mcp\r\nHost: x\r\n").err(), Some(400));
        assert_eq!(
            parse_head("GET http://127.0.0.1/mcp HTTP/1.1\r\nHost: x\r\n").err(),
            Some(400)
        );
        assert_eq!(
            parse_head("GET /mcp HTTP/1.1\r\nHost: x\r\n folded\r\n").err(),
            Some(400)
        );
        assert_eq!(
            parse_head("GET /mcp HTTP/1.1\r\nBad Header: x\r\n").err(),
            Some(400)
        );
    }

    #[test]
    fn terminator_finding_and_tokens() {
        assert_eq!(find_terminator(b"a\r\n\r\nb"), Some(5));
        assert_eq!(find_terminator(b"a\r\n"), None);
        assert!(is_token("Content-Type"));
        assert!(!is_token("Bad Header"));
        assert!(!is_token(""));
    }
}

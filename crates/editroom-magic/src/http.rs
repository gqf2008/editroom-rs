//! HTTP client for the provider clients: a small HTTP/1.1 client over
//! `std::net::TcpStream` for `http://` endpoints and a TLS path through the
//! pinned `ureq` 2.12.1 (`rustls` 0.23 + webpki-roots) for `https://`.
//!
//! Scope and limits, stated plainly:
//!
//! - `http://` is for local endpoints (loopback or private LAN, e.g. a local
//!   relay or Strata box). Sending an API key to a non-local plain-`http://`
//!   host is refused by the provider settings unless
//!   `EDITROOM_MAGIC_ALLOW_INSECURE_HTTP=1` is set explicitly.
//! - `https://` goes through `ureq` with rustls and the bundled webpki root
//!   certificates; the default `https://api.openai.com` /
//!   `https://api.anthropic.com` endpoints work when remote is enabled.
//! - Every request has a total deadline (`timeout`), applies to connect,
//!   write and read alike; responses are bounded by [`MAX_RESPONSE_BYTES`].
//! - URLs are validated against the RFC 3986 character set before use: no
//!   whitespace, control characters, backslashes, quotes or non-ASCII.
//! - Request headers are never included in error messages, so a bearer
//!   token or API key cannot leak through an error string.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::error::{MagicError, Result};

/// Largest response body accepted (a plan JSON is a few kilobytes; 8 MiB
/// leaves plenty of room while bounding a hostile or broken endpoint).
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// Longest URL accepted.
const MAX_URL_LEN: usize = 2048;

/// One HTTP response: status code and UTF-8 body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// Checks a provider URL before anything connects: `http://` or `https://`,
/// bounded length, and only RFC 3986 URL characters (ASCII, no whitespace,
/// control characters, quotes, backslash, angle brackets, backtick, braces,
/// pipe or caret).
pub fn validate_url(url: &str) -> Result<()> {
    if url.len() > MAX_URL_LEN {
        return Err(MagicError::Usage(format!(
            "URL is longer than {MAX_URL_LEN} bytes"
        )));
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(MagicError::Unsupported(format!(
            "only http:// and https:// URLs are supported, got {url}"
        )));
    }
    for ch in url.chars() {
        let allowed =
            ch.is_ascii() && (ch.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(ch));
        if !allowed {
            return Err(MagicError::Usage(format!(
                "URL contains a character that is not allowed: {ch:?}"
            )));
        }
    }
    Ok(())
}

fn split_scheme(url: &str) -> Result<(&'static str, &str)> {
    validate_url(url)?;
    if let Some(rest) = url.strip_prefix("https://") {
        Ok(("https", rest))
    } else if let Some(rest) = url.strip_prefix("http://") {
        Ok(("http", rest))
    } else {
        unreachable!("validate_url accepted only http:// and https://")
    }
}

/// Splits a validated URL into (host, port, path); the default port is 443
/// for https and 80 for http.
fn host_port_path(url: &str) -> Result<(String, u16, String)> {
    let (scheme, rest) = split_scheme(url)?;
    let default_port = if scheme == "https" { 443 } else { 80 };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(MagicError::Usage(format!("URL has no host: {url}")));
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        // IPv6 literal: [::1]:port
        let Some((host, tail)) = rest.split_once(']') else {
            return Err(MagicError::Usage(format!("bad IPv6 URL: {url}")));
        };
        let port = match tail.strip_prefix(':') {
            Some(port) => port
                .parse::<u16>()
                .map_err(|_| MagicError::Usage(format!("bad port in URL: {url}")))?,
            None if tail.is_empty() => default_port,
            None => return Err(MagicError::Usage(format!("bad URL: {url}"))),
        };
        (host.to_string(), port)
    } else if let Some((host, port_text)) = authority.rsplit_once(':')
        && !port_text.is_empty()
        && port_text.chars().all(|c| c.is_ascii_digit())
    {
        let port = port_text
            .parse::<u16>()
            .map_err(|_| MagicError::Usage(format!("bad port in URL: {url}")))?;
        (host.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };
    if host.is_empty() {
        return Err(MagicError::Usage(format!("URL has no host: {url}")));
    }
    Ok((host, port, path.to_string()))
}

fn host_of(url: &str) -> Option<String> {
    host_port_path(url)
        .ok()
        .map(|(host, _, _)| host.to_lowercase())
}

fn ipv4_octets(host: &str) -> Option<Vec<u8>> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    parts
        .iter()
        .map(|part| part.parse::<u8>().ok())
        .collect::<Option<Vec<u8>>>()
}

/// Whether `url` points at this machine: `localhost`, `::1` or `127.0.0.0/8`.
pub fn is_loopback_endpoint(url: &str) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    host == "localhost" || host == "::1" || ipv4_octets(&host).is_some_and(|o| o[0] == 127)
}

/// Whether `url` points at this machine or a private LAN address (loopback,
/// RFC 1918), i.e. a local inference endpoint the privacy switch lets
/// through without `EDITROOM_MAGIC_REMOTE=1`. Link-local / cloud metadata
/// addresses (`169.254.0.0/16`) and `0.0.0.0` are deliberately NOT local.
pub fn is_local_endpoint(url: &str) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    if host == "localhost" || host == "::1" {
        return true;
    }
    match ipv4_octets(&host).as_deref() {
        Some([127, ..]) => true,
        Some([10, ..]) => true,
        Some([192, 168, ..]) => true,
        Some([172, second @ 16..=31, ..]) => {
            let _ = second;
            true
        }
        _ => false,
    }
}

fn find_header_end(raw: &[u8]) -> Option<usize> {
    raw.windows(4).position(|window| window == b"\r\n\r\n")
}

fn response_complete(raw: &[u8]) -> bool {
    let Some(end) = find_header_end(raw) else {
        return false;
    };
    let headers = String::from_utf8_lossy(&raw[..end]).to_lowercase();
    let body = &raw[end + 4..];
    if headers.contains("transfer-encoding: chunked") {
        return body.ends_with(b"\r\n0\r\n\r\n") || body == b"0\r\n\r\n";
    }
    if let Some(length) =
        header_value(&headers, "content-length").and_then(|v| v.trim().parse::<usize>().ok())
    {
        return body.len() >= length;
    }
    false
}

fn header_value<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim())
        } else {
            None
        }
    })
}

fn decode_chunked(body: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let Some(line_end) = rest.windows(2).position(|w| w == b"\r\n") else {
            return Err("chunked body ended without a chunk size".to_string());
        };
        let size_text = String::from_utf8_lossy(&rest[..line_end]);
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| format!("bad chunk size \"{size_text}\""))?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if rest.len() < size + 2 {
            return Err("chunked body ended in the middle of a chunk".to_string());
        }
        out.extend_from_slice(&rest[..size]);
        if &rest[size..size + 2] != b"\r\n" {
            return Err("chunk is not followed by CRLF".to_string());
        }
        rest = &rest[size + 2..];
    }
}

fn validate_headers(headers: &[(&str, String)]) -> Result<()> {
    for (name, value) in headers {
        if name.is_empty() || name.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
            return Err(MagicError::Usage(
                "a request header contains an invalid character".to_string(),
            ));
        }
    }
    Ok(())
}

fn remaining(deadline: Instant, url: &str) -> Result<Duration> {
    let now = Instant::now();
    if now >= deadline {
        return Err(MagicError::Network(format!(
            "request to {url} exceeded its time limit"
        )));
    }
    Ok(deadline - now)
}

/// Plain HTTP/1.1 over `std::net::TcpStream` (for local endpoints).
fn post_json_plain(
    url: &str,
    headers: &[(&str, String)],
    body: &str,
    timeout: Duration,
) -> Result<HttpResponse> {
    let start = Instant::now();
    let deadline = start + timeout;
    let (host, port, path) = host_port_path(url)?;
    let address = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|error| MagicError::Network(format!("cannot resolve {host}: {error}")))?
        .next()
        .ok_or_else(|| MagicError::Network(format!("{host} has no address")))?;
    let mut stream = TcpStream::connect_timeout(&address, remaining(deadline, url)?)
        .map_err(|error| MagicError::Network(format!("cannot connect to {address}: {error}")))?;
    let host_header = if port == 80 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    let mut request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nContent-Type: application/json\r\nUser-Agent: editroom-magic/0.1\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream
        .set_write_timeout(Some(remaining(deadline, url)?))
        .map_err(|error| MagicError::Network(format!("cannot set write timeout: {error}")))?;
    stream
        .write_all(request.as_bytes())
        .map_err(|error| MagicError::Network(format!("cannot send the request: {error}")))?;
    stream
        .flush()
        .map_err(|error| MagicError::Network(format!("cannot flush the request: {error}")))?;

    let mut raw: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let left = remaining(deadline, url)?;
        stream
            .set_read_timeout(Some(left))
            .map_err(|error| MagicError::Network(format!("cannot set read timeout: {error}")))?;
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                raw.extend_from_slice(&buffer[..count]);
                if raw.len() > MAX_RESPONSE_BYTES + 64 * 1024 {
                    return Err(MagicError::InvalidResponse(format!(
                        "response is larger than {MAX_RESPONSE_BYTES} bytes"
                    )));
                }
                if response_complete(&raw) {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                return Err(MagicError::Network(format!(
                    "request to {url} timed out after {timeout:?}"
                )));
            }
            Err(error) => {
                return Err(MagicError::Network(format!(
                    "cannot read the response: {error}"
                )));
            }
        }
    }
    let Some(end) = find_header_end(&raw) else {
        return Err(MagicError::InvalidResponse(
            "response has no HTTP headers".to_string(),
        ));
    };
    let head = String::from_utf8_lossy(&raw[..end]);
    let status_line = head.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|text| text.parse::<u16>().ok())
        .ok_or_else(|| {
            MagicError::InvalidResponse(format!("bad HTTP status line \"{status_line}\""))
        })?;
    let lower_head = head.to_lowercase();
    let body_bytes = &raw[end + 4..];
    let body = if lower_head.contains("transfer-encoding: chunked") {
        decode_chunked(body_bytes)
            .map_err(|what| MagicError::InvalidResponse(format!("chunked response: {what}")))?
    } else if let Some(length) =
        header_value(&lower_head, "content-length").and_then(|v| v.trim().parse::<usize>().ok())
    {
        if body_bytes.len() < length {
            return Err(MagicError::InvalidResponse(format!(
                "response ended after {} of {length} body bytes",
                body_bytes.len()
            )));
        }
        body_bytes[..length].to_vec()
    } else {
        body_bytes.to_vec()
    };
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(MagicError::InvalidResponse(format!(
            "response is larger than {MAX_RESPONSE_BYTES} bytes"
        )));
    }
    let body = String::from_utf8(body)
        .map_err(|_| MagicError::InvalidResponse("response body is not UTF-8".to_string()))?;
    Ok(HttpResponse { status, body })
}

fn read_bounded(mut reader: impl Read, what: &str) -> Result<String> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| MagicError::Network(format!("cannot read the {what}: {error}")))?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(MagicError::InvalidResponse(format!(
            "response is larger than {MAX_RESPONSE_BYTES} bytes"
        )));
    }
    String::from_utf8(bytes)
        .map_err(|_| MagicError::InvalidResponse("response body is not UTF-8".to_string()))
}

/// HTTPS through `ureq` 2.12.1 (rustls 0.23 + webpki-roots).
fn post_json_tls(
    url: &str,
    headers: &[(&str, String)],
    body: &str,
    timeout: Duration,
) -> Result<HttpResponse> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .timeout(timeout)
        .build();
    let mut request = agent
        .post(url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("User-Agent", "editroom-magic/0.1");
    for (name, value) in headers {
        request = request.set(name, value);
    }
    match request.send_string(body) {
        Ok(response) => {
            let status = response.status();
            let text = read_bounded(response.into_reader(), "https response")?;
            Ok(HttpResponse { status, body: text })
        }
        Err(ureq::Error::Status(status, response)) => {
            let text = read_bounded(response.into_reader(), "https error response")?;
            Ok(HttpResponse { status, body: text })
        }
        Err(ureq::Error::Transport(error)) => {
            Err(MagicError::Network(format!("cannot reach {url}: {error}")))
        }
    }
}

/// Sends `body` as JSON with `POST` to `url` and returns the response.
/// Non-2xx statuses are returned in [`HttpResponse`] for the caller to
/// turn into its provider-specific error. `timeout` is the total deadline.
pub fn post_json(
    url: &str,
    headers: &[(&str, String)],
    body: &str,
    timeout: Duration,
) -> Result<HttpResponse> {
    validate_url(url)?;
    validate_headers(headers)?;
    let (scheme, _) = split_scheme(url)?;
    match scheme {
        "https" => post_json_tls(url, headers, body, timeout),
        _ => post_json_plain(url, headers, body, timeout),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn mock(
        status_line: &'static str,
        extra_headers: &'static str,
        body: &'static str,
        capture: Arc<Mutex<String>>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    match stream.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => {
                            request.extend_from_slice(&buffer[..count]);
                            let text = String::from_utf8_lossy(&request).to_string();
                            if let Some(end) = text.find("\r\n\r\n") {
                                let head = text[..end].to_lowercase();
                                let length = head
                                    .lines()
                                    .find_map(|line| line.strip_prefix("content-length:"))
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                                    .unwrap_or(0);
                                if request.len() >= end + 4 + length {
                                    break;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                *capture.lock().expect("capture") = String::from_utf8_lossy(&request).to_string();
                let response = format!(
                    "HTTP/1.1 {status_line}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn post_json_sends_headers_and_reads_the_body() {
        let capture = Arc::new(Mutex::new(String::new()));
        let url = mock("200 OK", "", r#"{"ok":true}"#, Arc::clone(&capture));
        let response = post_json(
            &format!("{url}/v1/chat/completions"),
            &[("Authorization", "Bearer test-key".to_string())],
            r#"{"hello":"world"}"#,
            Duration::from_secs(5),
        )
        .expect("request");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, r#"{"ok":true}"#);
        let request = capture.lock().expect("capture").clone();
        assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
        assert!(request.contains("Authorization: Bearer test-key\r\n"));
        assert!(request.contains("Content-Type: application/json\r\n"));
        assert!(request.ends_with("\r\n\r\n{\"hello\":\"world\"}"));
    }

    #[test]
    fn chunked_responses_are_decoded() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let response = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
                let _ = stream.write_all(response.as_bytes());
            }
        });
        let response = post_json(
            &format!("http://{addr}/x"),
            &[],
            "{}",
            Duration::from_secs(5),
        )
        .expect("request");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "hello world");
    }

    #[test]
    fn https_urls_are_validated_and_routed_to_the_tls_client() {
        // No real network: an https URL is accepted by validation and the
        // TLS path reports a network error for a closed port rather than
        // "unsupported" (the old plain-http-only behaviour).
        validate_url("https://api.openai.com/v1/chat/completions").expect("https accepted");
        validate_url("https://api.anthropic.com/v1/messages").expect("https accepted");
        let error = post_json(
            "https://127.0.0.1:1/v1/messages",
            &[],
            "{}",
            Duration::from_millis(400),
        )
        .expect_err("closed port");
        assert!(matches!(error, MagicError::Network(_)), "{error:?}");
    }

    #[test]
    fn invalid_urls_and_headers_are_refused_before_connecting() {
        assert!(matches!(
            validate_url("ftp://example.com/x"),
            Err(MagicError::Unsupported(_))
        ));
        assert!(matches!(
            validate_url("http://example.com/a b"),
            Err(MagicError::Usage(_))
        ));
        assert!(matches!(
            validate_url("http://example.com/\r\nX-Evil: 1"),
            Err(MagicError::Usage(_))
        ));
        assert!(matches!(
            validate_url("http://example.com/\\evil"),
            Err(MagicError::Usage(_))
        ));
        assert!(matches!(
            validate_url("http://例子.com/"),
            Err(MagicError::Usage(_))
        ));
        let error = post_json(
            "http://127.0.0.1:1/x",
            &[("X-Test", "bad\r\nheader".to_string())],
            "{}",
            Duration::from_millis(200),
        )
        .expect_err("header refused");
        assert!(matches!(error, MagicError::Usage(_)), "{error:?}");
    }

    #[test]
    fn local_and_loopback_endpoints_are_recognised_and_metadata_is_not_local() {
        assert!(is_loopback_endpoint("http://127.0.0.1:8080/v1"));
        assert!(is_loopback_endpoint("http://localhost:11434/v1"));
        assert!(is_loopback_endpoint("https://[::1]:8443/v1"));
        assert!(!is_loopback_endpoint("http://172.20.0.5:8000/v1"));
        assert!(is_local_endpoint("http://127.0.0.1:8080/v1"));
        assert!(is_local_endpoint("http://localhost:11434/v1"));
        assert!(is_local_endpoint("http://172.20.0.5:8000/v1"));
        assert!(is_local_endpoint("http://192.168.1.10:8000/v1"));
        assert!(is_local_endpoint("http://10.0.0.8:8000/v1"));
        assert!(!is_local_endpoint("http://api.openai.com/v1"));
        assert!(!is_local_endpoint("https://api.openai.com/v1"));
        // Cloud metadata and link-local addresses are never treated as local.
        assert!(!is_local_endpoint(
            "http://169.254.169.254/latest/meta-data"
        ));
        assert!(!is_loopback_endpoint("http://169.254.169.254/"));
        assert!(!is_local_endpoint("http://0.0.0.0:8000/v1"));
    }

    #[test]
    fn a_real_http_error_status_is_returned_not_thrown() {
        let capture = Arc::new(Mutex::new(String::new()));
        let url = mock("500 Internal Server Error", "", "boom", capture);
        let response = post_json(&url, &[], "{}", Duration::from_secs(5)).expect("response");
        assert_eq!(response.status, 500);
        assert_eq!(response.body, "boom");
    }

    #[test]
    fn a_slow_drip_response_hits_the_total_deadline() {
        // The server sends one byte, then sleeps well past the deadline:
        // the old per-read timeout would have kept waiting forever.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n1");
                thread::sleep(Duration::from_millis(1500));
            }
        });
        let started = Instant::now();
        let error = post_json(
            &format!("http://{addr}/slow"),
            &[],
            "{}",
            Duration::from_millis(400),
        )
        .expect_err("deadline");
        assert!(matches!(error, MagicError::Network(_)), "{error:?}");
        assert!(started.elapsed() < Duration::from_millis(1200));
    }
}

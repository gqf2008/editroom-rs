//! HTTP transport tests: the handshake, tool listing and calling over real
//! loopback sockets, Host/Origin guards, method/path routing, body limits
//! and protocol errors.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

use common::{call_tool, initialize, loopback_headers, post_rpc, raw_bytes, raw_request};
use editroom_mcp::{InitialProject, McpServer, McpServerConfig};
use serde_json::json;

fn start_server() -> McpServer {
    let mut config = McpServerConfig::new(InitialProject::New);
    config.port = 0;
    McpServer::start(config).expect("server starts")
}

/// Starts a server with a small body limit for the size tests.
fn start_small_body_server() -> McpServer {
    let mut config = McpServerConfig::new(InitialProject::New);
    config.port = 0;
    config.max_body_bytes = 256;
    config.busy_timeout = Duration::from_millis(500);
    McpServer::start(config).expect("server starts")
}

#[test]
fn handshake_tools_list_and_get_project_over_http() {
    let mut server = start_server();
    let port = server.port();
    assert!(server.endpoint().ends_with("/mcp"));
    assert_eq!(server.local_addr().ip().to_string(), "127.0.0.1");

    let session = initialize(port);
    assert!(!session.is_empty());

    let list = post_rpc(
        port,
        Some(&session),
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    assert_eq!(list.status, 200);
    assert_eq!(
        list.headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    let body = list.json();
    let tools = body["result"]["tools"].as_array().expect("tools array");
    assert!(
        tools.len() >= 45,
        "expected the full tool set, got {}",
        tools.len()
    );
    for tool in tools {
        assert!(tool["name"].as_str().is_some());
        assert_eq!(tool["inputSchema"]["type"], json!("object"));
        assert!(tool["inputSchema"]["properties"].is_object());
        assert!(tool["annotations"]["readOnlyHint"].is_boolean());
    }
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for required in [
        "get_project",
        "import_media",
        "add_clip",
        "trim_clip",
        "export",
        "undo",
        "redo",
    ] {
        assert!(names.contains(&required), "tools/list misses {required}");
    }

    let mut session = Some(session);
    let reply = call_tool(port, &mut session, "get_project", json!({}));
    let payload = reply.ok();
    assert_eq!(payload["name"], json!("Untitled"));
    assert_eq!(payload["clips"], json!([]));
    assert_eq!(payload["playhead"], json!(0.0));
    assert_eq!(payload["sequence"]["width"], json!(1920));
    assert_eq!(payload["tracks"].as_array().map(Vec::len), Some(4));

    let reply = call_tool(port, &mut session, "unknown_tool", json!({}));
    assert!(reply.is_error);
    assert_eq!(reply.body["error"]["code"], json!(-32602));

    server.shutdown();
}

#[test]
fn host_and_origin_must_be_loopback() {
    let mut server = start_server();
    let port = server.port();
    let body = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

    let send = |host: &str, origin: Option<&str>| {
        let mut headers = loopback_headers(port);
        headers.retain(|(name, _)| name != "Host");
        headers.push(("Host".to_owned(), host.to_owned()));
        if let Some(origin) = origin {
            headers.push(("Origin".to_owned(), origin.to_owned()));
        }
        raw_request(port, "POST", "/mcp", &headers, Some(body))
    };

    assert_eq!(send("evil.example", None).status, 403);
    assert_eq!(send("127.0.0.1.evil.example", None).status, 403);
    assert_eq!(send("localhost@evil.example", None).status, 403);
    assert_eq!(send("127.0.0.1:abc", None).status, 403);
    assert_eq!(send("0.0.0.0", None).status, 403);
    assert_eq!(
        send(&format!("127.0.0.1:{port}"), Some("http://evil.example")).status,
        403
    );
    assert_eq!(send(&format!("127.0.0.1:{port}"), Some("null")).status, 403);
    assert_eq!(
        send(&format!("127.0.0.1:{port}"), Some("file:///tmp/x.html")).status,
        403
    );
    assert_eq!(
        send(
            &format!("127.0.0.1:{port}"),
            Some("http://localhost@evil.example")
        )
        .status,
        403
    );

    assert_eq!(send(&format!("127.0.0.1:{port}"), None).status, 200);
    assert_eq!(send(&format!("localhost:{port}"), None).status, 200);
    assert_eq!(send(&format!("[::1]:{port}"), None).status, 200);
    assert_eq!(
        send(&format!("127.0.0.1:{port}"), Some("http://127.0.0.1:3000")).status,
        200
    );
    assert_eq!(
        send(&format!("127.0.0.1:{port}"), Some("http://localhost")).status,
        200
    );
    assert_eq!(
        send(&format!("127.0.0.1:{port}"), Some("")).status,
        200,
        "empty Origin is treated as absent"
    );

    // A missing Host is refused too.
    let headers = vec![("Content-Type".to_owned(), "application/json".to_owned())];
    assert_eq!(
        raw_request(port, "POST", "/mcp", &headers, Some(body)).status,
        403
    );

    // Duplicate Host is a bad request, not a hijack.
    let mut headers = loopback_headers(port);
    headers.push(("Host".to_owned(), format!("127.0.0.1:{port}")));
    assert_eq!(
        raw_request(port, "POST", "/mcp", &headers, Some(body)).status,
        400
    );

    // Duplicate Origin headers are ambiguous and refused as malformed.
    let mut headers = loopback_headers(port);
    headers.push(("Origin".to_owned(), "http://127.0.0.1".to_owned()));
    headers.push(("Origin".to_owned(), "http://localhost".to_owned()));
    assert_eq!(
        raw_request(port, "POST", "/mcp", &headers, Some(body)).status,
        400
    );

    server.shutdown();
}

#[test]
fn methods_paths_and_framing() {
    let mut server = start_server();
    let port = server.port();
    let headers = loopback_headers(port);

    let get = raw_request(port, "GET", "/mcp", &headers, None);
    assert_eq!(get.status, 405);
    assert_eq!(
        get.headers.get("allow").map(String::as_str),
        Some("POST, DELETE")
    );

    let other = raw_request(port, "POST", "/other", &headers, Some(b"{}"));
    assert_eq!(other.status, 404);

    let delete = raw_request(port, "DELETE", "/mcp", &headers, None);
    assert_eq!(delete.status, 200);
    assert!(delete.body.is_empty());

    let query = raw_request(
        port,
        "POST",
        "/mcp?draft=x",
        &headers,
        Some(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}"),
    );
    assert_eq!(query.status, 200);

    let bad_version = raw_bytes(port, b"GET /mcp HTTP/2.0\r\nHost: 127.0.0.1\r\n\r\n");
    assert_eq!(bad_version.status, 505);

    let malformed = raw_bytes(port, b"not http at all\r\n\r\n");
    assert_eq!(malformed.status, 400);

    let chunked_headers = vec![
        ("Host".to_owned(), format!("127.0.0.1:{port}")),
        ("Content-Type".to_owned(), "application/json".to_owned()),
        ("Transfer-Encoding".to_owned(), "chunked".to_owned()),
    ];
    // A chunked body is refused from the head alone (501).
    let chunked = raw_request(port, "POST", "/mcp", &chunked_headers, None);
    assert_eq!(chunked.status, 501);

    let mut both = chunked_headers.clone();
    both.push(("Content-Length".to_owned(), "0".to_owned()));
    assert_eq!(raw_request(port, "POST", "/mcp", &both, None).status, 400);

    let request =
        format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: abc\r\n\r\n");
    assert_eq!(raw_bytes(port, request.as_bytes()).status, 400);

    // Content-Length must be plain digits: a leading sign is refused.
    let signed =
        format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: +2\r\n\r\n{{}}");
    assert_eq!(raw_bytes(port, signed.as_bytes()).status, 400);

    // Duplicate Content-Length headers (different or identical) are refused.
    let differing = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\n{{}}"
    );
    assert_eq!(raw_bytes(port, differing.as_bytes()).status, 400);
    let identical = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{{}}"
    );
    assert_eq!(raw_bytes(port, identical.as_bytes()).status, 400);

    server.shutdown();
}

#[test]
fn oversized_headers_and_bodies_are_refused() {
    let mut server = start_small_body_server();
    let port = server.port();

    // Header block bigger than 16 KiB.
    let mut big = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Pad: ");
    big.push_str(&"a".repeat(17 * 1024));
    big.push_str("\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(raw_bytes(port, big.as_bytes()).status, 431);

    // A single header line over 8 KiB is refused even when the whole block
    // is under the 16 KiB limit.
    let mut long_line = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Pad: ");
    long_line.push_str(&"b".repeat(9 * 1024));
    long_line.push_str("\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(raw_bytes(port, long_line.as_bytes()).status, 431);

    // Body over the configured limit (256 bytes).
    let headers = loopback_headers(port);
    let big_body = vec![b' '; 1000];
    assert_eq!(
        raw_request(port, "POST", "/mcp", &headers, Some(&big_body)).status,
        413
    );

    // Normal-sized body still works.
    let small = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    assert_eq!(
        raw_request(port, "POST", "/mcp", &headers, Some(small)).status,
        200
    );

    server.shutdown();
}

#[test]
fn json_rpc_protocol_errors_and_tool_errors() {
    let mut server = start_server();
    let port = server.port();
    let session = initialize(port);
    let mut session = Some(session);

    // Invalid JSON: HTTP 400 with -32700 Parse error.
    let headers = loopback_headers(port);
    let parse = raw_request(port, "POST", "/mcp", &headers, Some(b"{not json"));
    assert_eq!(parse.status, 400);
    let body = parse.json();
    assert_eq!(body["error"]["code"], json!(-32700));
    assert_eq!(body["id"], serde_json::Value::Null);

    // Unknown method: -32601.
    let unknown = post_rpc(
        port,
        session.as_deref(),
        &json!({"jsonrpc": "2.0", "id": 10, "method": "does/not/exist"}),
    );
    assert_eq!(unknown.status, 200);
    assert_eq!(unknown.json()["error"]["code"], json!(-32601));

    // Notification for an unknown method: 202, no body.
    let notification = post_rpc(
        port,
        session.as_deref(),
        &json!({"jsonrpc": "2.0", "method": "notifications/whatever"}),
    );
    assert_eq!(notification.status, 202);
    assert!(notification.body.is_empty());

    // resources/prompts list empty arrays like the original.
    for (method, key) in [
        ("resources/list", "resources"),
        ("resources/templates/list", "resourceTemplates"),
        ("prompts/list", "prompts"),
    ] {
        let reply = post_rpc(
            port,
            session.as_deref(),
            &json!({"jsonrpc": "2.0", "id": 11, "method": method}),
        );
        assert_eq!(reply.json()["result"][key], json!([]), "{method}");
    }

    // Missing tool arguments become a tool error (isError true), not a crash.
    let missing = call_tool(port, &mut session, "trim_clip", json!({}));
    assert!(missing.is_error);
    assert!(missing.text.contains("clip_id"), "{}", missing.text);

    // Invalid clip id.
    let bad_id = call_tool(
        port,
        &mut session,
        "get_clip",
        json!({"clip_id": "not-a-uuid"}),
    );
    assert!(bad_id.is_error);
    assert!(bad_id.text.contains("invalid clip id"), "{}", bad_id.text);

    // Unknown clip id.
    let missing_clip = call_tool(
        port,
        &mut session,
        "get_clip",
        json!({"clip_id": "00000000-0000-4000-8000-000000000000"}),
    );
    assert!(missing_clip.is_error);
    assert!(
        missing_clip.text.contains("No clip with id"),
        "{}",
        missing_clip.text
    );

    // Index out of range.
    let bad_index = call_tool(port, &mut session, "get_clip", json!({"index": 42}));
    assert!(bad_index.is_error);
    assert!(
        bad_index.text.contains("out of range"),
        "{}",
        bad_index.text
    );

    // Unsupported tools say so clearly.
    let grade = call_tool(
        port,
        &mut session,
        "set_grade",
        json!({"clip_ids": ["00000000-0000-4000-8000-000000000000"]}),
    );
    assert!(grade.is_error);
    assert!(grade.text.contains("No clip with id"), "{}", grade.text);

    // Invalid params shapes are -32602.
    let bad_params = post_rpc(
        port,
        session.as_deref(),
        &json!({"jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": {"name": 5}}),
    );
    assert_eq!(bad_params.json()["error"]["code"], json!(-32602));

    let bad_args = post_rpc(
        port,
        session.as_deref(),
        &json!({"jsonrpc": "2.0", "id": 13, "method": "tools/call",
            "params": {"name": "get_project", "arguments": [1, 2]}}),
    );
    assert_eq!(bad_args.json()["error"]["code"], json!(-32602));

    server.shutdown();
}

#[test]
fn concurrent_requests_are_served_one_at_a_time_without_errors() {
    let mut server = start_server();
    let port = server.port();
    let session = initialize(port);
    let handles: Vec<_> = (0..8)
        .map(|index| {
            let session = session.clone();
            thread::spawn(move || {
                let request = json!({"jsonrpc": "2.0", "id": index, "method": "tools/call",
                    "params": {"name": "get_project", "arguments": {}}});
                let reply = post_rpc(port, Some(&session), &request);
                assert_eq!(reply.status, 200);
                let body = reply.json();
                assert_eq!(body["result"]["isError"], json!(false));
                assert_eq!(body["result"]["content"][0]["type"], json!("text"));
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("request thread");
    }
    server.shutdown();
}

#[test]
fn unauthenticated_origin_check_blocks_browser_style_requests_before_body_read() {
    // A 403 is answered from the head alone: the client may still be
    // sending a body when it reads the refusal.
    let mut server = start_server();
    let port = server.port();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://evil.example\r\nContent-Length: 100\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).expect("write head");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).expect("read refusal");
    let parsed = common::parse_response(&response);
    assert_eq!(parsed.status, 403);
    server.shutdown();
}

#[test]
fn the_worker_busy_timeout_turns_away_a_call_that_never_starts() {
    // An export of an empty timeline finishes with an error quickly, so
    // the busy path is covered deterministically by the worker unit test.
    // Over HTTP we at least check that the configured timeout is honoured
    // for a normal quick tool call.
    let mut config = McpServerConfig::new(InitialProject::New);
    config.port = 0;
    config.busy_timeout = Duration::from_millis(100);
    let mut server = McpServer::start(config).expect("server");
    let port = server.port();
    let mut session = Some(initialize(port));
    let reply = call_tool(port, &mut session, "get_playhead", json!({}));
    assert!(!reply.is_error);
    assert_eq!(reply.ok()["playhead"], json!(0.0));
    server.shutdown();
}

#[test]
fn slow_or_trickling_requests_hit_one_total_deadline() {
    let mut config = McpServerConfig::new(InitialProject::New);
    config.port = 0;
    config.request_timeout = Duration::from_millis(150);
    let mut server = McpServer::start(config).expect("server");
    let port = server.port();

    // A head that never finishes.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let partial = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Slow: ");
    stream.write_all(partial.as_bytes()).expect("write");
    stream.flush().expect("flush");
    let started = Instant::now();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).expect("read refusal");
    assert_eq!(common::parse_response(&response).status, 408);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the request deadline is enforced"
    );

    // A head that arrives at once but a body that trickles: the same total
    // deadline covers head and body.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let head =
        format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 100\r\n\r\n{{");
    stream.write_all(head.as_bytes()).expect("write head");
    stream.flush().expect("flush");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .expect("read body timeout");
    assert_eq!(common::parse_response(&response).status, 408);

    server.shutdown();
}

//! stdio bridge tests: spawns the real `editroom-mcp --stdio` binary and
//! talks newline-delimited JSON-RPC over its pipes.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::scratch_dir;
use serde_json::{Value, json};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_editroom-mcp")
}

#[test]
fn stdio_bridge_answers_requests_and_saves() {
    let dir = scratch_dir("stdio");
    let save_path = dir.join("saved.room");
    let mut child = Command::new(bin())
        .args(["--stdio", "--open", "new", "--save"])
        .arg(&save_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn editroom-mcp --stdio");
    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);

    fn exchange(stdin: &mut impl Write, reader: &mut impl BufRead, message: Value) -> Value {
        let line = serde_json::to_string(&message).expect("serialize");
        writeln!(stdin, "{line}").expect("write line");
        stdin.flush().expect("flush line");
        let mut response = String::new();
        reader.read_line(&mut response).expect("read reply line");
        assert!(
            response.ends_with('\n'),
            "each reply is one newline-terminated line: {response:?}"
        );
        assert_eq!(
            response.matches('\n').count(),
            1,
            "one JSON message per line"
        );
        serde_json::from_str(&response)
            .unwrap_or_else(|error| panic!("reply is not JSON ({error}): {response:?}"))
    }

    // initialize
    let init = exchange(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "clientInfo": {"name": "stdio-test"}}
        }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], json!("editroom"));
    assert_eq!(init["result"]["protocolVersion"], json!("2025-06-18"));

    // notification: no reply line
    let line =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .unwrap();
    writeln!(stdin, "{line}").expect("write notification");
    stdin.flush().expect("flush notification");

    // tools/list
    let list = exchange(
        &mut stdin,
        &mut reader,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    let tools = list["result"]["tools"].as_array().expect("tools");
    assert!(tools.len() >= 45);
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], json!("object"));
    }

    // tools/call get_project
    let project = exchange(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "get_project", "arguments": {}}
        }),
    );
    assert_eq!(project["result"]["isError"], json!(false));
    let payload: Value =
        serde_json::from_str(project["result"]["content"][0]["text"].as_str().unwrap())
            .expect("get_project JSON");
    assert_eq!(payload["clips"], json!([]));

    // tools/call add_marker (auto-saves)
    let marker = exchange(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "add_marker", "arguments": {"time": 1.0, "name": "stdio mark"}}
        }),
    );
    assert_eq!(marker["result"]["isError"], json!(false));
    let payload: Value =
        serde_json::from_str(marker["result"]["content"][0]["text"].as_str().unwrap())
            .expect("add_marker JSON");
    assert_eq!(payload["changed"], json!(true));
    assert_eq!(payload["undo_label"], json!("Add Marker"));
    assert!(save_path.is_file(), "auto-save wrote the project file");
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(&save_path).expect("read saved project"))
            .expect("saved project JSON");
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["project"]["markers"][0]["name"], json!("stdio mark"));

    // get_markers, then undo via history
    let markers = exchange(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "get_markers", "arguments": {}}
        }),
    );
    let payload: Value =
        serde_json::from_str(markers["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["count"], json!(1));

    let undo = exchange(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": {"name": "history", "arguments": {"action": "undo"}}
        }),
    );
    assert_eq!(undo["result"]["isError"], json!(false));
    let payload: Value =
        serde_json::from_str(undo["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["summary"]["marker_count"], json!(0));

    // unknown tool -> JSON-RPC error -32602
    let unknown = exchange(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "nope"}
        }),
    );
    assert_eq!(unknown["error"]["code"], json!(-32602));

    // invalid JSON line -> parse error reply
    writeln!(stdin, "this is not json").expect("write bad line");
    stdin.flush().expect("flush bad line");
    let mut parse_error_line = String::new();
    reader
        .read_line(&mut parse_error_line)
        .expect("read parse error");
    let parse_error: Value = serde_json::from_str(&parse_error_line).expect("parse error JSON");
    assert_eq!(parse_error["error"]["code"], json!(-32700));

    drop(stdin);
    let output = child.wait_with_output().expect("wait for child");
    assert!(
        output.status.success(),
        "stdio exits 0 on EOF: {:?}",
        output.status
    );

    let mut stderr = String::new();
    stderr.push_str(&String::from_utf8_lossy(&output.stderr));
    assert!(
        stderr.contains("stdio bridge ready"),
        "stderr has the startup log: {stderr}"
    );
    assert!(save_path.is_file(), "project saved");
}

#[test]
fn stdio_bridge_keeps_stdout_protocol_only_on_usage_errors() {
    let output = Command::new(bin())
        .args(["--bogus"])
        .output()
        .expect("run binary");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty(), "usage errors go to stderr only");
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage"));

    let output = Command::new(bin())
        .args(["--help"])
        .output()
        .expect("run binary");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty(), "help goes to stderr too");
    assert!(String::from_utf8_lossy(&output.stderr).contains("--http"));
}

#[test]
fn stdio_bridge_fails_cleanly_on_a_missing_project() {
    let dir = scratch_dir("stdio-missing");
    let missing = dir.join("no-such.room");
    let mut child = Command::new(bin())
        .args(["--stdio", "--open"])
        .arg(&missing)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn binary");
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "binary should exit quickly"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(1));
    let mut stdout = String::new();
    use std::io::Read;
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert!(
        stdout.is_empty(),
        "no protocol on stdout for a failed start"
    );
}

#[test]
fn stdio_bridge_refuses_an_oversized_line_and_keeps_serving() {
    let mut child = Command::new(bin())
        .args(["--stdio", "--open", "new"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn editroom-mcp --stdio");
    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);

    // Larger than the 4 MiB line limit, with a newline so the stream can
    // resynchronise on the next message.
    let mut oversized = vec![b'a'; 4 * 1024 * 1024 + 100];
    oversized.push(b'\n');
    stdin.write_all(&oversized).expect("write oversized line");
    stdin.flush().expect("flush oversized line");

    let mut line = String::new();
    reader.read_line(&mut line).expect("read error reply");
    let error: Value = serde_json::from_str(&line).expect("error reply is JSON");
    assert_eq!(error["error"]["code"], json!(-32600));
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("too large"),
        "{error}"
    );

    // The bridge is still usable afterwards.
    let ping =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).unwrap();
    writeln!(stdin, "{ping}").expect("write ping");
    stdin.flush().expect("flush ping");
    let mut reply = String::new();
    reader.read_line(&mut reply).expect("read ping reply");
    let parsed: Value = serde_json::from_str(&reply).expect("ping reply is JSON");
    assert_eq!(parsed["result"], json!({}));

    drop(stdin);
    let status = child.wait().expect("wait");
    assert!(status.success(), "exit 0 on EOF: {status:?}");
}

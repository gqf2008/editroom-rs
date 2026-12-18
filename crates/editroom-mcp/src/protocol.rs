//! JSON-RPC 2.0 / MCP protocol handling shared by the HTTP server and the
//! stdio bridge: the handshake, tool listing, tool calls and error replies.
//!
//! Behaviour follows the original `MCP/MCPServer.swift` (`MCPHandler`):
//! protocol versions, server info, capabilities, the empty resources and
//! prompts lists, and tool results shaped `{content:[{type:"text",text}],
//! isError}`. Notifications (a message without an `id` member) get no JSON
//! reply.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::util::{lock, uuid_string};

/// Protocol versions the server speaks, newest first (the original list).
pub(crate) const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// The server info returned by `initialize`.
pub(crate) const SERVER_NAME: &str = "editroom";
pub(crate) const SERVER_TITLE: &str = "Editroom";
pub(crate) const SERVER_VERSION: &str = "1.0";

/// A tool failure: reported inside an MCP tool result with `isError: true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolError {
    pub message: String,
}

impl ToolError {
    pub(crate) fn new(message: impl Into<String>) -> ToolError {
        ToolError {
            message: message.into(),
        }
    }
}

/// What a tool call did when the handler was reached.
pub(crate) enum ToolCallOutcome {
    /// The tool ran and produced a result (or a tool-level error).
    Result(Result<Value, ToolError>),
    /// The single worker was not free within the busy timeout: the call was
    /// not run and nothing changed.
    Busy,
    /// The worker is gone (server shutting down).
    Stopped,
}

/// The result of dispatching one JSON-RPC message.
pub(crate) struct DispatchOutcome {
    /// HTTP status for the HTTP transport (200 for replies, 202 for
    /// notifications; the stdio bridge ignores it).
    pub status: u16,
    /// JSON body to send back; `None` for notifications.
    pub body: Option<Value>,
    /// `Mcp-Session-Id` header the HTTP transport should send, if any.
    pub session: Option<String>,
}

/// The tools a server exposes, with a quick name set for validation.
pub(crate) struct ToolRegistry {
    pub defs: Vec<Value>,
    pub names: HashSet<String>,
}

impl ToolRegistry {
    pub(crate) fn new(defs: Vec<Value>) -> ToolRegistry {
        let names = defs
            .iter()
            .filter_map(|def| def.get("name").and_then(Value::as_str))
            .map(str::to_owned)
            .collect();
        ToolRegistry { defs, names }
    }
}

/// Connected clients, tracked for logging and `DELETE /mcp` (the original
/// keeps a client per session).
#[derive(Default)]
pub(crate) struct SessionStore {
    sessions: Mutex<HashMap<String, SessionInfo>>,
}

pub(crate) struct SessionInfo {
    pub client: String,
    pub last_seen: Instant,
}

impl SessionStore {
    pub(crate) fn new() -> SessionStore {
        SessionStore::default()
    }

    /// Mints a fresh session id for `initialize`, remembering the client's
    /// reported name.
    pub(crate) fn create(&self, client: Option<&str>) -> String {
        let id = uuid_string(uuid::Uuid::new_v4());
        let mut sessions = lock(&self.sessions);
        if sessions.len() >= 256 {
            // Bound the table: drop the oldest sessions.
            let excess = sessions.len() - 255;
            evict_oldest(&mut sessions, excess);
        }
        sessions.insert(
            id.clone(),
            SessionInfo {
                client: client.unwrap_or("Agent").to_owned(),
                last_seen: Instant::now(),
            },
        );
        id
    }

    /// Notes activity for a session id; unknown ids are remembered so the
    /// client shows up like the original's `"Agent"` fallback. The table
    /// stays bounded at 256 entries (the oldest session is evicted).
    pub(crate) fn touch(&self, id: &str) {
        if id.is_empty() {
            return;
        }
        let mut sessions = lock(&self.sessions);
        if let Some(info) = sessions.get_mut(id) {
            info.last_seen = Instant::now();
            return;
        }
        if sessions.len() >= 256 {
            evict_oldest(&mut sessions, 1);
        }
        sessions.insert(
            id.to_owned(),
            SessionInfo {
                client: "Agent".to_owned(),
                last_seen: Instant::now(),
            },
        );
    }

    /// Forgets a session (`DELETE /mcp`).
    pub(crate) fn remove(&self, id: &str) {
        if !id.is_empty() {
            lock(&self.sessions).remove(id);
        }
    }

    /// The display name of a session, for log lines.
    pub(crate) fn client_name(&self, id: &str) -> Option<String> {
        lock(&self.sessions).get(id).map(|info| info.client.clone())
    }
}

/// Removes the `count` least-recently-seen sessions (bounded session table).
fn evict_oldest(sessions: &mut HashMap<String, SessionInfo>, count: usize) {
    let mut ordered: Vec<(String, Instant)> = sessions
        .iter()
        .map(|(key, info)| (key.clone(), info.last_seen))
        .collect();
    ordered.sort_by_key(|(_, seen)| *seen);
    for (key, _) in ordered.into_iter().take(count) {
        sessions.remove(&key);
    }
}

/// The handshake instructions, adapted from the original's `MCPTools.instructions`.
pub(crate) fn instructions() -> &'static str {
    "Editroom is a video editor. Times are in seconds. Video tracks are V1, V2, … (V1 is the bottom; higher tracks cover lower ones) and audio tracks are A1, A2, …. A video with sound is placed as a linked pair: moving, trimming or deleting either moves both. Start with get_project and list_media; get_timeline, list_clips, get_clip, find_clip, find_empty_space and clip_at_time find things on the cut. Each edit is one undo step with a label and can be undone with undo/redo (or history). save persists the project; export writes the cut to an mp4 file (pass overwrite to replace an existing file). Some tools of the original app (grades, transitions, speed, text, freeze, duplicate, detach audio, move) are listed but return an 'unsupported' error in this build because the headless editor core does not implement them yet."
}

/// The JSON-RPC `result` envelope for `id`.
pub(crate) fn ok(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// The JSON-RPC `error` envelope for `id`.
pub(crate) fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// A `tools/call` failure result (`isError: true`).
pub(crate) fn tool_failure(message: &str) -> Value {
    json!({"content": [{"type": "text", "text": message}], "isError": true})
}

/// A `tools/call` success result: the payload pretty-printed JSON as text.
///
/// A payload carrying `__mcp_content` (an array of MCP content blocks, used
/// by the picture tools `look_at_media` / `get_frame`) is sent as those
/// blocks directly — the original's `[image, text]` shape — instead of a
/// JSON text block.
pub(crate) fn tool_success(payload: &Value) -> Value {
    if let Some(blocks) = payload.get("__mcp_content").and_then(Value::as_array) {
        return json!({"content": blocks, "isError": false});
    }
    let text = serde_json::to_string_pretty(payload).unwrap_or_else(|_| "{}".to_owned());
    json!({"content": [{"type": "text", "text": text}], "isError": false})
}

/// The busy reply for a tool call that was not taken in time.
pub(crate) fn busy_tool_result(name: &str, wait_seconds: u64) -> Value {
    tool_failure(&format!(
        "Editroom MCP is busy: its tool worker has not taken {name} for {wait_seconds} seconds, so it was not run and nothing changed. Wait a little and try again."
    ))
}

/// The JSON-RPC id of a request object; `None` when the member is absent
/// (a notification).
fn message_id(object: &Map<String, Value>) -> Option<Value> {
    object.get("id").cloned()
}

/// Validates that a JSON-RPC id is a string, a number or null.
fn valid_id(id: &Value) -> bool {
    matches!(id, Value::Null | Value::String(_) | Value::Number(_))
}

/// Dispatches one parsed JSON-RPC message.
///
/// `call` runs a tool on whatever backend the transport has: the HTTP
/// server submits to the single worker with a busy timeout, the stdio bridge
/// calls its in-process engine directly.
pub(crate) fn dispatch(
    message: &Value,
    registry: &ToolRegistry,
    sessions: &SessionStore,
    client_session: Option<&str>,
    wait_seconds: u64,
    call: &mut dyn FnMut(&str, Value) -> ToolCallOutcome,
) -> DispatchOutcome {
    let Some(object) = message.as_object() else {
        return DispatchOutcome {
            status: 400,
            body: Some(error(
                Value::Null,
                -32600,
                "Invalid Request: the body must be a JSON object",
            )),
            session: None,
        };
    };
    let id = message_id(object);
    let session = client_session
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    // `jsonrpc` is optional in this server (like the original, which never
    // checked it) but must be "2.0" when present.
    if let Some(version) = object.get("jsonrpc")
        && version.as_str() != Some("2.0")
    {
        return reply(
            200,
            error(
                id.unwrap_or(Value::Null),
                -32600,
                "Invalid Request: jsonrpc must be \"2.0\"",
            ),
            session,
        );
    }
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return reply(
            200,
            error(
                id.unwrap_or(Value::Null),
                -32600,
                "Invalid Request: method is required",
            ),
            session,
        );
    };
    let Some(id) = id else {
        // A notification: no JSON-RPC reply is ever sent (HTTP 202).
        return DispatchOutcome {
            status: 202,
            body: None,
            session,
        };
    };
    if !valid_id(&id) {
        return reply(
            200,
            error(
                Value::Null,
                -32600,
                "Invalid Request: id must be a string, number or null",
            ),
            session,
        );
    }
    let params = object.get("params");
    match method {
        "initialize" => {
            let params = match params {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => Some(map),
                Some(_) => {
                    return reply(
                        200,
                        error(id, -32602, "Invalid params: params must be an object"),
                        session,
                    );
                }
            };
            let asked = params
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str);
            let negotiated = match asked {
                Some(version) if PROTOCOL_VERSIONS.contains(&version) => version,
                _ => PROTOCOL_VERSIONS[0],
            };
            let client = params
                .and_then(|p| p.get("clientInfo"))
                .and_then(Value::as_object)
                .and_then(|info| info.get("name"))
                .and_then(Value::as_str);
            let new_session = sessions.create(client);
            let result = json!({
                "protocolVersion": negotiated,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {
                    "name": SERVER_NAME,
                    "title": SERVER_TITLE,
                    "version": SERVER_VERSION,
                },
                "instructions": instructions(),
            });
            DispatchOutcome {
                status: 200,
                body: Some(ok(id, result)),
                session: Some(new_session),
            }
        }
        "ping" => {
            if let Some(s) = &session {
                sessions.touch(s);
            }
            reply(200, ok(id, json!({})), session)
        }
        "tools/list" => {
            if let Some(s) = &session {
                sessions.touch(s);
            }
            reply(200, ok(id, json!({"tools": registry.defs})), session)
        }
        "resources/list" => {
            if let Some(s) = &session {
                sessions.touch(s);
            }
            reply(200, ok(id, json!({"resources": []})), session)
        }
        "resources/templates/list" => {
            if let Some(s) = &session {
                sessions.touch(s);
            }
            reply(200, ok(id, json!({"resourceTemplates": []})), session)
        }
        "prompts/list" => {
            if let Some(s) = &session {
                sessions.touch(s);
            }
            reply(200, ok(id, json!({"prompts": []})), session)
        }
        "tools/call" => {
            if let Some(s) = &session {
                sessions.touch(s);
            }
            let Some(params) = params.and_then(Value::as_object) else {
                return reply(
                    200,
                    error(
                        id,
                        -32602,
                        "Invalid params: tools/call needs a params object",
                    ),
                    session,
                );
            };
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return reply(
                    200,
                    error(id, -32602, "Invalid params: tools/call needs a tool name"),
                    session,
                );
            };
            if !registry.names.contains(name) {
                return reply(
                    200,
                    error(id, -32602, &format!("Unknown tool: {name}")),
                    session,
                );
            }
            let arguments = match params.get("arguments") {
                None | Some(Value::Null) => Value::Object(Map::new()),
                Some(Value::Object(map)) => Value::Object(map.clone()),
                Some(_) => {
                    return reply(
                        200,
                        error(id, -32602, "Invalid params: arguments must be an object"),
                        session,
                    );
                }
            };
            let result = match call(name, arguments) {
                ToolCallOutcome::Result(Ok(payload)) => tool_success(&payload),
                ToolCallOutcome::Result(Err(failure)) => tool_failure(&failure.message),
                ToolCallOutcome::Busy => busy_tool_result(name, wait_seconds),
                ToolCallOutcome::Stopped => {
                    return reply(
                        200,
                        error(id, -32000, "Editroom MCP is shutting down."),
                        session,
                    );
                }
            };
            reply(200, ok(id, result), session)
        }
        other => reply(
            200,
            error(id, -32601, &format!("Method not found: {other}")),
            session,
        ),
    }
}

fn reply(status: u16, body: Value, session: Option<String>) -> DispatchOutcome {
    DispatchOutcome {
        status,
        body: Some(body),
        session,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> ToolRegistry {
        ToolRegistry::new(vec![json!({
            "name": "echo",
            "description": "echo test tool",
            "inputSchema": {"type": "object", "properties": {}}
        })])
    }

    fn call_echo(name: &str, args: Value) -> ToolCallOutcome {
        if name == "echo" {
            ToolCallOutcome::Result(Ok(args))
        } else {
            ToolCallOutcome::Result(Err(ToolError::new("unknown")))
        }
    }

    #[test]
    fn initialize_negotiates_versions_and_mints_a_session() {
        let (reg, sessions) = (registry(), SessionStore::new());
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-03-26", "clientInfo": {"name": "SmokeScript"}}});
        let out = dispatch(&msg, &reg, &sessions, None, 15, &mut call_echo);
        assert_eq!(out.status, 200);
        let body = out.body.expect("body");
        assert_eq!(body["id"], json!(1));
        assert_eq!(body["result"]["protocolVersion"], json!("2025-03-26"));
        assert_eq!(body["result"]["serverInfo"]["name"], json!("editroom"));
        assert_eq!(body["result"]["serverInfo"]["version"], json!("1.0"));
        assert_eq!(
            body["result"]["capabilities"]["tools"]["listChanged"],
            json!(false)
        );
        assert!(
            body["result"]["instructions"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert!(out.session.is_some());
        assert_eq!(
            sessions.client_name(out.session.as_deref().unwrap()),
            Some("SmokeScript".to_owned())
        );
    }

    #[test]
    fn initialize_falls_back_to_the_newest_version_for_unknown_requests() {
        let msg = json!({"jsonrpc": "2.0", "id": "abc", "method": "initialize",
            "params": {"protocolVersion": "1999-01-01"}});
        let out = dispatch(
            &msg,
            &registry(),
            &SessionStore::new(),
            None,
            15,
            &mut call_echo,
        );
        assert_eq!(
            out.body.expect("body")["result"]["protocolVersion"],
            json!("2025-06-18")
        );
    }

    #[test]
    fn notification_without_id_gets_no_body_and_status_202() {
        let msg = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let out = dispatch(
            &msg,
            &registry(),
            &SessionStore::new(),
            None,
            15,
            &mut call_echo,
        );
        assert_eq!(out.status, 202);
        assert!(out.body.is_none());
    }

    #[test]
    fn ping_and_empty_lists_answer_like_the_original() {
        let (reg, sessions) = (registry(), SessionStore::new());
        for (method, key) in [
            ("ping", None),
            ("resources/list", Some("resources")),
            ("resources/templates/list", Some("resourceTemplates")),
            ("prompts/list", Some("prompts")),
        ] {
            let msg = json!({"jsonrpc": "2.0", "id": 7, "method": method});
            let out = dispatch(&msg, &reg, &sessions, None, 15, &mut call_echo);
            let body = out.body.expect("body");
            assert_eq!(body["id"], json!(7), "{method}");
            if let Some(key) = key {
                assert_eq!(body["result"][key], json!([]), "{method}");
            } else {
                assert_eq!(body["result"], json!({}), "{method}");
            }
        }
    }

    #[test]
    fn tools_list_returns_the_registry() {
        let msg = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
        let out = dispatch(
            &msg,
            &registry(),
            &SessionStore::new(),
            None,
            15,
            &mut call_echo,
        );
        let body = out.body.expect("body");
        assert_eq!(body["result"]["tools"][0]["name"], json!("echo"));
        assert_eq!(
            body["result"]["tools"][0]["inputSchema"]["type"],
            json!("object")
        );
    }

    #[test]
    fn tools_call_wraps_results_and_errors_in_content() {
        let (reg, sessions) = (registry(), SessionStore::new());
        let msg = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "echo", "arguments": {"x": 1.5}}});
        let body = dispatch(&msg, &reg, &sessions, None, 15, &mut call_echo)
            .body
            .expect("body");
        assert_eq!(body["result"]["isError"], json!(false));
        let text = body["result"]["content"][0]["text"].as_str().expect("text");
        let parsed: Value = serde_json::from_str(text).expect("payload json");
        assert_eq!(parsed["x"], json!(1.5));

        let msg = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "echo", "arguments": 5}});
        let body = dispatch(&msg, &reg, &sessions, None, 15, &mut call_echo)
            .body
            .expect("body");
        assert_eq!(body["error"]["code"], json!(-32602));

        let msg = json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "nope"}});
        let body = dispatch(&msg, &reg, &sessions, None, 15, &mut call_echo)
            .body
            .expect("body");
        assert_eq!(body["error"]["code"], json!(-32602));
        assert!(
            body["error"]["message"]
                .as_str()
                .expect("message")
                .contains("Unknown tool")
        );
    }

    #[test]
    fn unknown_method_is_32601_and_bad_requests_are_32600() {
        let (reg, sessions) = (registry(), SessionStore::new());
        let out = dispatch(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "nope"}),
            &reg,
            &sessions,
            None,
            15,
            &mut call_echo,
        );
        assert_eq!(out.body.expect("body")["error"]["code"], json!(-32601));

        let out = dispatch(&json!([1, 2, 3]), &reg, &sessions, None, 15, &mut call_echo);
        assert_eq!(out.status, 400);
        assert_eq!(out.body.expect("body")["error"]["code"], json!(-32600));

        let out = dispatch(
            &json!({"jsonrpc": "1.0", "id": 2, "method": "ping"}),
            &reg,
            &sessions,
            None,
            15,
            &mut call_echo,
        );
        assert_eq!(out.body.expect("body")["error"]["code"], json!(-32600));

        let out = dispatch(
            &json!({"jsonrpc": "2.0", "method": "ping"}),
            &reg,
            &sessions,
            None,
            15,
            &mut call_echo,
        );
        assert_eq!(out.status, 202, "no id means notification");
    }

    #[test]
    fn busy_and_stopped_outcomes_are_rendered() {
        let (reg, sessions) = (registry(), SessionStore::new());
        let msg =
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "echo"}});
        let body = dispatch(&msg, &reg, &sessions, None, 15, &mut |_, _| {
            ToolCallOutcome::Busy
        })
        .body
        .expect("body");
        assert_eq!(body["result"]["isError"], json!(true));
        assert!(
            body["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("busy")
        );

        let body = dispatch(&msg, &reg, &sessions, None, 15, &mut |_, _| {
            ToolCallOutcome::Stopped
        })
        .body
        .expect("body");
        assert_eq!(body["error"]["code"], json!(-32000));
    }

    #[test]
    fn the_session_table_is_bounded() {
        let store = SessionStore::new();
        for index in 0..300 {
            let id = store.create(Some(&format!("client-{index}")));
            assert!(!id.is_empty());
        }
        // Creating past the cap evicts the oldest sessions.
        let mut live = 0;
        for index in 0..300 {
            if store.client_name(&format!("client-{index}")).is_some() {
                live += 1;
            }
        }
        assert!(live <= 256, "table bounded to 256 (found {live})");
        // Touching unknown ids also stays bounded.
        for index in 0..300 {
            store.touch(&format!("unknown-{index}"));
        }
        let mut total = 0;
        for index in 0..300 {
            if store.client_name(&format!("unknown-{index}")).is_some() {
                total += 1;
            }
        }
        assert!(total <= 256, "unknown touches remain bounded ({total})");
    }

    #[test]
    fn session_id_is_echoed_on_later_replies() {
        let (reg, sessions) = (registry(), SessionStore::new());
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        let out = dispatch(&msg, &reg, &sessions, Some("S-1"), 15, &mut call_echo);
        assert_eq!(out.session.as_deref(), Some("S-1"));
        assert!(
            sessions.client_name("S-1").is_some(),
            "unknown sessions are remembered"
        );
        sessions.remove("S-1");
        assert!(sessions.client_name("S-1").is_none());
    }
}

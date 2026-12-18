//! The stdio bridge (`editroom-mcp --stdio`): newline-delimited JSON-RPC on
//! stdin/stdout, the MCP stdio transport, backed by the same in-process
//! tool handler as the HTTP server. Only protocol frames go to stdout; logs
//! go to stderr.

use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::Value;

use crate::engine::Engine;
use crate::protocol::{
    self, DispatchOutcome, SessionStore, ToolCallOutcome, ToolError, ToolRegistry, error,
};
use crate::tools;

/// Largest accepted stdin line (matches the HTTP body limit's spirit).
const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Runs the stdio loop until stdin closes. Returns the process exit code.
pub(crate) fn run(engine: &mut Engine) -> i32 {
    let registry = ToolRegistry::new(tools::definitions());
    let sessions = SessionStore::new();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    loop {
        let (line, too_long) = match read_line_limited(&mut reader, MAX_LINE_BYTES) {
            Ok(result) => result,
            Err(error) => {
                eprintln!("editroom-mcp: reading stdin failed: {error}");
                engine.shutdown();
                return 1;
            }
        };
        if line.is_empty() && !too_long {
            break;
        }
        if too_long {
            let reply = error(Value::Null, -32600, "Invalid Request: message too large");
            if write_line(&mut writer, &reply).is_err() {
                engine.shutdown();
                return 1;
            }
            continue;
        }
        let text = String::from_utf8_lossy(&line);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let outcome = match serde_json::from_str::<Value>(trimmed) {
            Err(_) => DispatchOutcome {
                status: 400,
                body: Some(error(Value::Null, -32700, "Parse error")),
                session: None,
            },
            Ok(message) => {
                let mut call = |name: &str, args: Value| -> ToolCallOutcome {
                    let map = match args {
                        Value::Object(map) => map,
                        _ => serde_json::Map::new(),
                    };
                    // A bug in a handler must not kill the stdio bridge.
                    let outcome = catch_unwind(AssertUnwindSafe(|| engine.call_tool(name, map)))
                        .unwrap_or_else(|_| {
                            eprintln!(
                                "editroom-mcp: the tool handler panicked while running {name}"
                            );
                            Err(ToolError::new("internal error: the tool handler panicked"))
                        });
                    ToolCallOutcome::Result(outcome)
                };
                protocol::dispatch(&message, &registry, &sessions, None, 15, &mut call)
            }
        };
        if let Some(body) = outcome.body
            && write_line(&mut writer, &body).is_err()
        {
            eprintln!("editroom-mcp: writing stdout failed (client closed the pipe?)");
            engine.shutdown();
            return 1;
        }
    }
    engine.shutdown();
    0
}

/// Reads one newline-terminated line with a bounded buffer: an over-long
/// line is discarded up to its newline and reported as `too_long`.
fn read_line_limited(reader: &mut impl BufRead, limit: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let available = match reader.fill_buf() {
            Ok(buffer) => buffer,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return Ok((line, too_long));
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let take = newline.map(|pos| pos + 1).unwrap_or(available.len());
        if !too_long {
            if line.len() + take > limit {
                too_long = true;
                line.clear();
            } else {
                line.extend_from_slice(&available[..take]);
            }
        }
        reader.consume(take);
        if newline.is_some() {
            return Ok((line, too_long));
        }
    }
}

fn write_line(writer: &mut impl Write, value: &Value) -> io::Result<()> {
    // Compact JSON never contains a raw newline (newlines in strings are
    // escaped), so one message is one line.
    let text = serde_json::to_string(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    writer.write_all(text.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}

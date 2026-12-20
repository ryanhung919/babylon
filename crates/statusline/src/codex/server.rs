//! The Codex transport: a stdio MCP server, one JSON-RPC message per line
//! (`docs/statusline.md`, Observed on Codex 0.179.0).
//!
//! Codex lists the server's tools once, finds the statusline entrypoint in
//! the tool's metadata, then reads that resource about once a second with
//! the displayed thread's snapshot in the request. Each read gets a tree,
//! whatever the snapshot holds: after an invalid response Codex stops
//! reading the provider until it is selected again.
//!
//! The server answers one line at a time and blocks on standard input in
//! between: no thread, timer or busy loop.

use std::io::{self, BufRead, Write};

use serde_json::{Map, Value, json};

/// The server's name in Codex's configuration and in `initialize`.
const SERVER_NAME: &str = "babylon-statusline";
/// The tool Codex is configured to read the statusline from.
const TOOL_NAME: &str = "statusline";
/// The resource Codex reads for each refresh of the footer.
pub const RESOURCE_URI: &str = "ui://babylon-statusline/footer";
/// Where in a read's parameters Codex puts the thread snapshot.
const SNAPSHOT_KEY: &str = "com.openai/codex-statusline-state";
/// The MCP version the server speaks, the one Codex's bundled starter uses.
const PROTOCOL_VERSION: &str = "2025-06-18";

/// The JSON-RPC errors the server gives.
const PARSE_ERROR: (i64, &str) = (-32700, "Parse error");
const INVALID_REQUEST: (i64, &str) = (-32600, "Invalid request");
const METHOD_NOT_FOUND: (i64, &str) = (-32601, "Method not found");
const UNKNOWN_TOOL: (i64, &str) = (-32602, "Unknown tool");
const RESOURCE_NOT_FOUND: (i64, &str) = (-32002, "Resource not found");

/// Serves requests from `input` until it closes, writing each reply as one
/// line to `output`. `tree` renders a read's snapshot, `None` when the read
/// carried none, at the time of that read. Returns an error only when
/// reading or writing fails.
pub fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut tree: impl FnMut(Option<&Value>) -> Value,
) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        // Blocks until a whole line arrives. 0 bytes: standard input closed.
        if input.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        if let Some(reply) = reply_to(&line, &mut tree) {
            serde_json::to_writer(&mut output, &reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

/// The reply to one line, or `None` for a notification, which gets none.
fn reply_to(line: &[u8], tree: &mut impl FnMut(Option<&Value>) -> Value) -> Option<Value> {
    let Ok(message) = serde_json::from_slice::<Value>(line) else {
        return Some(reply(Value::Null, Err(PARSE_ERROR)));
    };
    let Some(request) = message.as_object() else {
        return Some(reply(Value::Null, Err(INVALID_REQUEST)));
    };
    // A request's ID is a string or a number. A message without one is a
    // notification, which is never answered, even when it is malformed.
    let id = match request.get("id") {
        None => return None,
        Some(id @ (Value::String(_) | Value::Number(_))) => id.clone(),
        Some(_) => return Some(reply(Value::Null, Err(INVALID_REQUEST))),
    };
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return Some(reply(id, Err(INVALID_REQUEST)));
    };
    let empty = Map::new();
    let params = request
        .get("params")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    Some(reply(id, answer(method, params, tree)))
}

/// The result of one request, or the error it gets.
fn answer(
    method: &str,
    params: &Map<String, Value>,
    tree: &mut impl FnMut(Option<&Value>) -> Value,
) -> Result<Value, (i64, &'static str)> {
    match method {
        // No `instructions`: the model would see them.
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {"tools": {}, "resources": {}},
            "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")}
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": [tool()]})),
        "tools/call" => {
            if params.get("name").and_then(Value::as_str) != Some(TOOL_NAME) {
                return Err(UNKNOWN_TOOL);
            }
            Ok(json!({"content": [{
                "type": "text",
                "text": "Babylon's statusline is shown in the Codex footer. This tool does nothing else."
            }]}))
        }
        "resources/list" => Ok(json!({"resources": [{
            "uri": RESOURCE_URI,
            "name": "footer",
            "mimeType": "application/json"
        }]})),
        "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
        "resources/read" => {
            if params.get("uri").and_then(Value::as_str) != Some(RESOURCE_URI) {
                return Err(RESOURCE_NOT_FOUND);
            }
            let snapshot = params.get("_meta").and_then(|meta| meta.get(SNAPSHOT_KEY));
            Ok(json!({"contents": [{
                "uri": RESOURCE_URI,
                "mimeType": "application/json",
                "text": tree(snapshot).to_string()
            }]}))
        }
        // Including `server/discover`, Codex's first request.
        _ => Err(METHOD_NOT_FOUND),
    }
}

/// The one tool, whose metadata points Codex at the footer resource. A
/// model can see it, so its description says calling it is no use.
fn tool() -> Value {
    json!({
        "name": TOOL_NAME,
        "title": "Babylon statusline",
        "description": "Feeds Babylon's statusline to the Codex footer, which Codex reads by itself. Calling this tool does nothing useful: it returns a short note and changes nothing.",
        "inputSchema": {"type": "object", "properties": {}},
        "_meta": {"openai/ui": {"entrypoints": [{
            "type": "statusline",
            "resourceUri": RESOURCE_URI
        }]}}
    })
}

/// A JSON-RPC reply carrying a result or an error.
fn reply(id: Value, outcome: Result<Value, (i64, &str)>) -> Value {
    match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": code, "message": message}
        }),
    }
}

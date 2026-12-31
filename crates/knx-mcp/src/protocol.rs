//! The messages of the Model Context Protocol, both with the version in every
//! request (from 2026-07-28) and with the older `initialize` handshake.

use serde_json::{Value, json};

use crate::tools::{self, Server};

const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

const INSTRUCTIONS: &str = "\
Edits KNX projects that ETS has exported, and programs devices on the bus. \
Open a project first, then use its handle in the other tools. Edits stay in \
memory until save_project. Never ask for a password in the chat: open_project \
takes the path of a password file or the name of a keychain entry, which the user \
creates. Never read the password yourself. plan_programming only reads from the device. \
Show its changes to the user and call program_device only after the user has \
agreed to exactly these changes, because it writes to a real device and \
restarts it. start_recording listens to the telegrams on the bus in the background \
and sends nothing. Stop it when it is not needed any more.";

/// Handles one message. `None` for messages that get no answer.
pub fn handle(server: &mut Server, line: &[u8]) -> Option<Value> {
    let Ok(message) = serde_json::from_slice::<Value>(line) else {
        return Some(error(&Value::Null, PARSE_ERROR, "not valid JSON", None));
    };
    let id = message.get("id")?;
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // An answer to a request that this server never sends.
        let is_answer = message.get("result").is_some() || message.get("error").is_some();
        return (!is_answer).then(|| error(id, INVALID_REQUEST, "the method is missing", None));
    };
    let none = json!({});
    let params = message.get("params").unwrap_or(&none);
    let version = params.get("_meta").and_then(|meta| meta.get(VERSION_KEY));
    if let Some(version) = version
        && version != MODERN
    {
        let data = json!({ "supported": supported(), "requested": version });
        let text = "Unsupported protocol version";
        return Some(error(id, UNSUPPORTED_VERSION, text, Some(data)));
    }

    let mut result = match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str);
            let version = LEGACY.into_iter().find(|v| Some(*v) == requested);
            json!({
                "protocolVersion": version.unwrap_or(LEGACY[0]),
                "capabilities": { "tools": {} },
                "serverInfo": server_info(),
                "instructions": INSTRUCTIONS,
            })
        }
        "server/discover" => json!({
            "supportedVersions": supported(),
            "capabilities": { "tools": {} },
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info() },
            "instructions": INSTRUCTIONS,
            "ttlMs": 3_600_000,
            "cacheScope": "public",
        }),
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": tools::list(),
            "ttlMs": 3_600_000,
            "cacheScope": "public",
        }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params.get("arguments").unwrap_or(&none);
            let Some(outcome) = server.call(name, arguments) else {
                let text = format!("unknown tool: {name}");
                return Some(error(id, INVALID_PARAMS, &text, None));
            };
            let (text, is_error) = match outcome {
                Ok(value) => (format!("{value:#}"), false),
                Err(text) => (text, true),
            };
            json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
        }
        _ => return Some(error(id, METHOD_NOT_FOUND, "unknown method", None)),
    };
    if method != "initialize" {
        result["resultType"] = json!("complete");
    }
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn supported() -> Vec<&'static str> {
    [MODERN].into_iter().chain(LEGACY).collect()
}

fn server_info() -> Value {
    json!({ "name": "knxcraft", "version": env!("CARGO_PKG_VERSION") })
}

fn error(id: &Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

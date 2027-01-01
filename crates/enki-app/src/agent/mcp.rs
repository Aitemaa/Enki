//! Model Context Protocol server over standard input and output: one JSON-RPC message per line.

use std::io::{BufRead, Write};

use enki_core::{APP_ID, APP_NAME, APP_VERSION};
use serde_json::{Value, json};

use super::schema;
use super::tools::{Reply, Session};

const CURRENT: &str = "2026-07-28";
/// Revisions that open with `initialize`, newest first.
const HANDSHAKE: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";

const INVALID_REQUEST: i32 = -32600;
const UNKNOWN_METHOD: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const PARSE_ERROR: i32 = -32700;
const UNSUPPORTED_VERSION: i32 = -32022;

const INSTRUCTIONS: &str = "Enki Darkroom edits photos without changing the original files. \
Call view_photo first and judge the picture itself, then edit_photo with a few changes, look at the \
result, and refine. Use save: false to try an idea. Fix exposure and white balance before color \
grading, and keep changes moderate unless asked for a strong look. Use masks for one part of the \
photo and heals for spots. save_preset keeps a look for other photos. Export only when asked for a file.";

struct Failure {
    code: i32,
    message: String,
    data: Option<Value>,
}

fn failure(code: i32, message: impl Into<String>) -> Failure {
    Failure {
        code,
        message: message.into(),
        data: None,
    }
}

/// Answers requests until standard input closes.
pub fn serve() -> Result<(), String> {
    let mut session = Session::default();
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .read_until(b'\n', &mut line)
            .map_err(|e| format!("cannot read standard input: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        if let Some(reply) = answer(&mut session, &line) {
            let sent = writeln!(out, "{reply}").and_then(|()| out.flush());
            if sent.is_err() {
                return Ok(());
            }
        }
    }
}

fn answer(session: &mut Session, line: &[u8]) -> Option<Value> {
    let (id, result) = match serde_json::from_slice::<Value>(line) {
        Err(e) => (Value::Null, Err(failure(PARSE_ERROR, e.to_string()))),
        Ok(msg) => {
            let id = msg.get("id").cloned();
            match (msg["method"].as_str(), id) {
                (Some(_), None) => return None,
                (None, Some(_)) if msg.get("result").or(msg.get("error")).is_some() => return None,
                (Some(method), Some(id)) if id.is_string() || id.is_number() => {
                    (id, handle(session, method, &msg["params"]))
                }
                _ => {
                    let wrong = failure(INVALID_REQUEST, "not a JSON-RPC request");
                    (Value::Null, Err(wrong))
                }
            }
        }
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(f) => {
            let mut error = json!({"code": f.code, "message": f.message});
            if let Some(data) = f.data {
                error["data"] = data;
            }
            json!({"jsonrpc": "2.0", "id": id, "error": error})
        }
    })
}

fn handle(session: &mut Session, method: &str, params: &Value) -> Result<Value, Failure> {
    let meta = &params["_meta"];
    let version = meta.get(VERSION_KEY);
    if let Some(v) = version {
        if v != CURRENT {
            return Err(Failure {
                data: Some(json!({"supported": [CURRENT], "requested": v})),
                ..failure(UNSUPPORTED_VERSION, "Unsupported protocol version")
            });
        }
        if !meta[CAPABILITIES_KEY].is_object() {
            let text = format!("_meta is missing {CAPABILITIES_KEY}");
            return Err(failure(INVALID_PARAMS, text));
        }
    }
    let server = json!({"name": APP_ID, "title": APP_NAME, "version": APP_VERSION});
    let capabilities = json!({"tools": {}});
    let mut result = match method {
        "initialize" if version.is_none() => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let agreed = HANDSHAKE.into_iter().find(|v| *v == asked);
            return Ok(json!({
                "protocolVersion": agreed.unwrap_or(HANDSHAKE[0]),
                "capabilities": capabilities,
                "serverInfo": server,
                "instructions": INSTRUCTIONS,
            }));
        }
        "ping" if version.is_none() => return Ok(json!({})),
        "server/discover" if version.is_none() => {
            return Err(failure(
                INVALID_PARAMS,
                format!("_meta is missing {VERSION_KEY}"),
            ));
        }
        "server/discover" => json!({
            "supportedVersions": [CURRENT],
            "capabilities": capabilities,
            "instructions": INSTRUCTIONS,
        }),
        "tools/list" => json!({"tools": schema::tools()}),
        "tools/call" => call(session, params)?,
        _ => {
            let text = format!("Method not found: {method}");
            return Err(failure(UNKNOWN_METHOD, text));
        }
    };
    if version.is_some() {
        result["resultType"] = "complete".into();
        result["_meta"] = json!({SERVER_KEY: server});
        if method != "tools/call" {
            result["ttlMs"] = 3_600_000.into();
            result["cacheScope"] = "public".into();
        }
    }
    Ok(result)
}

fn call(session: &mut Session, params: &Value) -> Result<Value, Failure> {
    let name = params["name"].as_str().unwrap_or_default();
    let tools = schema::tools();
    if !tools
        .as_array()
        .into_iter()
        .flatten()
        .any(|t| t["name"] == name)
    {
        return Err(failure(INVALID_PARAMS, format!("Unknown tool: {name}")));
    }
    let none = json!({});
    let args = params.get("arguments").unwrap_or(&none);
    Ok(match session.call(name, args) {
        Ok(Reply { data, image }) => {
            let mut content = vec![json!({"type": "text", "text": data.to_string()})];
            content.extend(image.map(
                |jpeg| json!({"type": "image", "data": base64(&jpeg), "mimeType": "image/jpeg"}),
            ));
            json!({"content": content, "isError": false})
        }
        Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
    })
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let byte = |i: usize| part.get(i).copied().unwrap_or(0) as usize;
        let word = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            out.push(if i <= part.len() {
                ALPHABET[word >> (18 - 6 * i) & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn base64_pads_every_length() {
        let text = [b"".as_slice(), b"f", b"fo", b"foo", b"foob"].map(base64);
        assert_eq!(text, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }
}

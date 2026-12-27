use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(feature = "rag")]
use aimem_core::LocalEmbedder;
use aimem_core::{AimemDb, Embedder};
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

mod code_tools;
mod codex;
mod memory_tools;
mod tool_specs;

use tool_specs::tool_specs;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Plain,
    Rag,
}

struct ServerState {
    db: AimemDb,
    db_path: PathBuf,
    mode: Mode,
    codes: bool,
    embedder: Mutex<Option<Arc<dyn Embedder>>>,
    load_embedder: fn() -> Result<Arc<dyn Embedder>>,
}

impl ServerState {
    fn new(db: AimemDb, db_path: PathBuf, mode: Mode, codes: bool) -> Self {
        Self {
            db,
            db_path,
            mode,
            codes,
            embedder: Mutex::new(None),
            load_embedder: || {
                #[cfg(feature = "rag")]
                {
                    Ok(Arc::new(
                        LocalEmbedder::new().context("failed to load local embedding model")?,
                    ))
                }
                #[cfg(not(feature = "rag"))]
                {
                    anyhow::bail!("RAG requires rebuilding aimem with --features rag")
                }
            },
        }
    }

    async fn embedder(&self) -> Result<Option<Arc<dyn Embedder>>> {
        if self.mode == Mode::Plain {
            return Ok(None);
        }

        let mut guard = self.embedder.lock().await;
        if let Some(ref embedder) = *guard {
            return Ok(Some(embedder.clone()));
        }

        let embedder = (self.load_embedder)()?;
        *guard = Some(embedder.clone());
        Ok(Some(embedder))
    }
}

pub(super) async fn run(db: AimemDb, db_path: PathBuf, mode: Mode, codes: bool) -> Result<()> {
    let state = ServerState::new(db, db_path, mode, codes);

    let stdin = io::stdin();
    let mut lines = io::BufReader::new(stdin).lines();

    while let Some(Ok(line)) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }

        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(err) => {
                let response = error_response(Value::Null, -32700, &format!("invalid JSON: {err}"));
                let mut stdout = io::stdout();
                writeln!(stdout, "{}", serde_json::to_string(&response)?)?;
                stdout.flush()?;
                continue;
            }
        };

        if let Some(response) = handle_request(&state, request).await {
            let mut stdout = io::stdout();
            writeln!(stdout, "{}", serde_json::to_string(&response)?)?;
            stdout.flush()?;
        }
    }

    Ok(())
}

async fn handle_request(state: &ServerState, request: Value) -> Option<Value> {
    let mut request = match request {
        Value::Object(request) => request,
        _ => Map::new(),
    };
    let req_id = request.remove("id").unwrap_or(Value::Null);
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");

    match method {
        "initialize" => Some(success_response(
            req_id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "aimem",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )),
        "notifications/initialized" => None,
        "tools/list" => Some(success_response(req_id, json!({ "tools": tool_specs() }))),
        "tools/call" => Some(handle_tool_call(state, req_id, request.remove("params")).await),
        _ => Some(error_response(
            req_id,
            -32601,
            &format!("Unknown method: {method}"),
        )),
    }
}

async fn handle_tool_call(state: &ServerState, req_id: Value, params: Option<Value>) -> Value {
    let mut params = match params {
        Some(Value::Object(params)) => params,
        _ => Map::new(),
    };
    let arguments = match params.remove("arguments") {
        Some(Value::Object(arguments)) => arguments,
        _ => Map::new(),
    };
    let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");

    let result = match tool_name {
        "aimem_status" => state.tool_status().await,
        "aimem_list_wings" => state.tool_list_wings().await,
        "aimem_list_rooms" => {
            state
                .tool_list_rooms(arguments.get("wing").and_then(Value::as_str))
                .await
        }
        "aimem_get_taxonomy" => state.tool_get_taxonomy().await,
        "aimem_get_aaak_spec" => state.tool_get_aaak_spec().await,
        "aimem_search" => {
            let query = match arguments.get("query").and_then(Value::as_str) {
                Some(query) if !query.is_empty() => query,
                _ => {
                    return error_response(
                        req_id,
                        -32602,
                        "aimem_search requires a non-empty `query`",
                    );
                }
            };
            let limit = positive_usize(&arguments, "limit").unwrap_or(5);
            state
                .tool_search(
                    query,
                    limit,
                    arguments.get("wing").and_then(Value::as_str),
                    arguments.get("room").and_then(Value::as_str),
                )
                .await
        }
        "aimem_check_duplicate" => {
            let content = match arguments.get("content").and_then(Value::as_str) {
                Some(content) if !content.is_empty() => content,
                _ => {
                    return error_response(
                        req_id,
                        -32602,
                        "aimem_check_duplicate requires non-empty `content`",
                    );
                }
            };
            state
                .tool_check_duplicate(
                    content,
                    arguments
                        .get("threshold")
                        .and_then(Value::as_f64)
                        .map(|value| value as f32)
                        .unwrap_or(0.9),
                    positive_usize(&arguments, "limit").unwrap_or(5),
                )
                .await
        }
        "aimem_add_drawer" => {
            let wing = match arguments.get("wing").and_then(Value::as_str) {
                Some(wing) if !wing.is_empty() => wing,
                _ => return error_response(req_id, -32602, "aimem_add_drawer requires `wing`"),
            };
            let room = match arguments.get("room").and_then(Value::as_str) {
                Some(room) if !room.is_empty() => room,
                _ => return error_response(req_id, -32602, "aimem_add_drawer requires `room`"),
            };
            let content = match arguments.get("content").and_then(Value::as_str) {
                Some(content) if !content.is_empty() => content,
                _ => {
                    return error_response(
                        req_id,
                        -32602,
                        "aimem_add_drawer requires non-empty `content`",
                    );
                }
            };
            state
                .tool_add_drawer(
                    wing,
                    room,
                    content,
                    arguments.get("source_file").and_then(Value::as_str),
                    arguments.get("added_by").and_then(Value::as_str),
                )
                .await
        }
        "aimem_delete_drawer" => {
            let drawer_id = match arguments.get("drawer_id").and_then(Value::as_str) {
                Some(drawer_id) if !drawer_id.is_empty() => drawer_id,
                _ => {
                    return error_response(
                        req_id,
                        -32602,
                        "aimem_delete_drawer requires `drawer_id`",
                    );
                }
            };
            state.tool_delete_drawer(drawer_id).await
        }
        "code_record_repo" if state.codes => {
            return error_response(
                req_id,
                -32000,
                "Codes accepts only Pi portable Drawer writes",
            );
        }
        "code_record_experience" | "code_record_command" | "code_record_round_summary"
            if state.codes =>
        {
            return error_response(
                req_id,
                -32000,
                "Codes accepts only Pi portable Drawer writes",
            );
        }
        "code_record_repo" => state.tool_code_record_repo(&arguments).await,
        "code_record_experience" => state.tool_code_record_experience(&arguments).await,
        "code_record_command" => state.tool_code_record_command(arguments).await,
        "code_record_round_summary" => state.tool_code_record_round_summary(arguments).await,
        "code_delete_experience" => {
            let drawer_id = match arguments.get("drawer_id").and_then(Value::as_str) {
                Some(drawer_id) if !drawer_id.is_empty() => drawer_id,
                _ => {
                    return error_response(
                        req_id,
                        -32602,
                        "code_delete_experience requires `drawer_id`",
                    );
                }
            };
            state.tool_code_delete_experience(drawer_id).await
        }
        "code_search_experience" => state.tool_code_search_experience(&arguments).await,
        "code_context" => state.tool_code_context(&arguments).await,
        _ => return error_response(req_id, -32601, &format!("Unknown tool: {tool_name}")),
    };

    match result.and_then(|payload| {
        serde_json::to_string_pretty(&payload).context("payload serialization failed")
    }) {
        Ok(text) => tool_success(req_id, text),
        Err(err) => error_response(req_id, -32000, &err.to_string()),
    }
}

fn required_str<'a>(arguments: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required `{key}`"))
}

fn positive_usize(arguments: &Map<String, Value>, key: &str) -> Option<usize> {
    arguments
        .get(key)
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .filter(|value| *value > 0)
}

fn success_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn tool_success(id: Value, text: String) -> Value {
    success_response(
        id,
        json!({
            "content": [
                {
                    "type": "text",
                    "text": text,
                }
            ]
        }),
    )
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn slugish(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests;

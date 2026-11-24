//! Model Context Protocol server, so any agent host (Claude, an IDE, Home
//! Assistant's MCP client, n8n…) can use this node: ask the mesh, search and
//! add to the replicated library, and read devices, watches and alerts.
//!
//! Streamable HTTP transport, answered with plain JSON: one POST carries one
//! JSON-RPC message. The node keeps no per-session state, so there is no
//! server-to-client stream and GET is refused.

use crate::{ingest, node::{InferRequest, Node}, protocol::Privacy, router::Strategy};
use axum::{
    extract::{FromRef, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

const SUPPORTED: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

fn tools() -> Value {
    json!([
        {
            "name": "ask",
            "description": "Ask the inferN mesh a question. It is answered by a model on this device or a paired one, grounded in the shared library unless retrieve is false.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string" },
                    "privacy": { "type": "string", "enum": ["device", "mesh", "cloud"], "description": "How far the prompt may travel. Default mesh." },
                    "node_id": { "type": "string", "description": "Run only on this node (see mesh_status)." },
                    "model": { "type": "string", "description": "Run only on a provider offering this model." },
                    "retrieve": { "type": "boolean", "description": "Ground the answer in the library. Default true." },
                    "max_output_tokens": { "type": "integer", "minimum": 1 }
                },
                "required": ["prompt"]
            }
        },
        {
            "name": "search_library",
            "description": "Search the replicated source library and return matching passages.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20 }
                },
                "required": ["query"]
            }
        },
        {
            "name": "add_note",
            "description": "Add a text note to the library. It replicates to every paired device.",
            "inputSchema": {
                "type": "object",
                "properties": { "title": { "type": "string" }, "body": { "type": "string" } },
                "required": ["title", "body"]
            }
        },
        {
            "name": "find_limits",
            "description": "The temperature and humidity limits a library source states (from list_sources), each with the sentence it came from. Numbers are checked against that sentence.",
            "inputSchema": {
                "type": "object",
                "properties": { "source_id": { "type": "string" } },
                "required": ["source_id"]
            }
        },
        {
            "name": "list_sources",
            "description": "List the documents and notes in the library.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "mesh_status",
            "description": "This node, its paired devices, which are online and the models each offers.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_devices",
            "description": "Equipment this node can sense or act on, with current readings.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_alerts",
            "description": "Alerts raised by watches, newest first.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn text_result(value: Value, is_error: bool) -> Value {
    let text = match &value {
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    let mut result = json!({ "content": [{ "type": "text", "text": text }], "isError": is_error });
    if value.is_object() {
        result["structuredContent"] = value;
    }
    result
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// Runs one tool. Errors in the tool itself come back as a result with
/// `isError`, so the calling model can read them; unknown tools are protocol errors.
async fn call_tool(node: &Arc<Node>, name: &str, args: &Value) -> Result<Value, (i64, String)> {
    let missing = |key: &str| Ok(text_result(json!(format!("missing argument: {key}")), true));
    match name {
        "ask" => {
            let Some(prompt) = arg_str(args, "prompt") else { return missing("prompt") };
            let privacy = match arg_str(args, "privacy") {
                Some(p) => match serde_json::from_value::<Privacy>(json!(p)) {
                    Ok(p) => p,
                    Err(_) => return Ok(text_result(json!(format!("unknown privacy: {p}")), true)),
                },
                None => Privacy::Mesh,
            };
            let request = InferRequest {
                prompt: prompt.to_string(),
                context: vec![],
                model: arg_str(args, "model").map(str::to_string),
                max_output_tokens: args.get("max_output_tokens").and_then(Value::as_u64).map(|n| n as u32),
                reasoning: false,
                privacy,
                strategy: arg_str(args, "node_id").map_or(Strategy::MostCapable, |id| Strategy::Specific(id.to_string())),
                retrieve: args.get("retrieve").and_then(Value::as_bool).unwrap_or(true),
                query: None,
                system: None,
                format: None,
                temperature: None,
                seed: None,
            };
            Ok(match node.infer(request).await {
                Ok(outcome) => text_result(serde_json::to_value(outcome).unwrap_or_default(), false),
                Err(failure) => text_result(serde_json::to_value(failure).unwrap_or_default(), true),
            })
        }
        "search_library" => {
            let Some(query) = arg_str(args, "query") else { return missing("query") };
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(4).clamp(1, 20) as usize;
            Ok(text_result(json!({ "results": node.knowledge().search(query, limit) }), false))
        }
        "add_note" => {
            let (Some(title), Some(body)) = (arg_str(args, "title"), arg_str(args, "body")) else { return missing("title and body") };
            Ok(match node.knowledge().put(title, "note", "note", &ingest::tidy(body), node.name()) {
                Ok(source) => {
                    node.knowledge_changed(format!("Added note “{}”", source.title));
                    node.publish("source.added", json!({ "source": source }));
                    text_result(json!({ "source": { "id": source.id, "title": source.title } }), false)
                }
                Err(e) => text_result(json!(e), true),
            })
        }
        "find_limits" => {
            let Some(id) = arg_str(args, "source_id") else { return missing("source_id") };
            Ok(match node.suggest_limits(id).await {
                Ok(limits) => text_result(json!({ "limits": limits }), false),
                Err(e) => text_result(json!(e), true),
            })
        }
        "list_sources" => Ok(text_result(json!({ "sources": node.knowledge().list() }), false)),
        "mesh_status" => Ok(text_result(serde_json::to_value(node.snapshot()).unwrap_or_default(), false)),
        "list_devices" => Ok(text_result(json!({ "devices": node.devices().list() }), false)),
        "list_alerts" => Ok(text_result(json!({ "alerts": node.watches().alerts() }), false)),
        other => Err((-32602, format!("unknown tool: {other}"))),
    }
}

async fn handle<S>(State(state): State<S>, Json(message): Json<Value>) -> Response
where
    Arc<Node>: FromRef<S>,
{
    // A notification or a response to us carries no id and gets no answer.
    let Some(id) = message.get("id").cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let node = Arc::<Node>::from_ref(&state);

    let outcome: Result<Value, (i64, String)> = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = SUPPORTED.iter().find(|v| **v == asked).unwrap_or(&SUPPORTED[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "inferN", "title": format!("inferN · {}", node.name()), "version": env!("CARGO_PKG_VERSION") },
                "instructions": "inferN is a private mesh of the user's own devices. Use ask for questions that need the user's documents or local models, search_library to read sources directly, and mesh_status to see which devices and models are available."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            call_tool(&node, name, &args).await
        }
        other => Err((-32601, format!("method not found: {other}"))),
    };

    Json(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    })
    .into_response()
}

pub fn router<S>() -> Router<S>
where
    Arc<Node>: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new().route("/", post(handle::<S>).get(|| async { StatusCode::METHOD_NOT_ALLOWED }))
}

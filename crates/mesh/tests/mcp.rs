//! An agent host talks to a node over MCP: handshake, tool discovery, and
//! calls that reach the library and the mesh's models.

use aetherion_mesh::{
    node::NodeConfig,
    protocol::{GenerateResponse, Locality, ProviderInfo},
    CallbackProvider, Node, Provider,
};
use serde_json::{json, Value};
use std::sync::Arc;

async fn node_with_model() -> Arc<Node> {
    let dir = std::env::temp_dir().join(format!("amp-test-{}-mcp", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = NodeConfig::new(dir, "desk");
    cfg.discovery = false;
    cfg.port = 0;
    cfg.refresh_every = std::time::Duration::from_secs(600);
    let model: Arc<dyn Provider> = Arc::new(CallbackProvider::new(
        "ollama",
        || ProviderInfo {
            id: "ollama".into(), kind: "ollama".into(), label: "ollama".into(), models: vec!["ollama-model".into()],
            locality: Locality::OnDevice, tier: 2, ready: true, detail: "test".into(),
            max_context_tokens: None, constraints: vec![], features: vec![],
        },
        |req| {
            let grounded = req.context.iter().any(|c| c.body.contains("-18"));
            Ok(GenerateResponse {
                text: if grounded { "Keep it below -18 °C.".into() } else { "I do not know.".into() },
                provider_id: "ollama".into(), model: "ollama-model".into(), latency_ms: 1,
            })
        },
    ));
    Node::start(cfg, vec![model]).await.expect("start node")
}

fn rpc(port: u16, id: u64, method: &str, params: Value) -> Value {
    let url = format!("http://127.0.0.1:{port}/mcp");
    ureq::post(&url)
        .send_json(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
        .expect("mcp request")
        .into_json()
        .expect("json reply")
}

fn call(port: u16, id: u64, tool: &str, arguments: Value) -> Value {
    let reply = rpc(port, id, "tools/call", json!({ "name": tool, "arguments": arguments }));
    let result = reply["result"].clone();
    assert_eq!(result["isError"], false, "{tool} failed: {reply}");
    result
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_host_uses_the_node_over_mcp() {
    let node = node_with_model().await;
    let port = node.port();

    tokio::task::spawn_blocking(move || {
        let init = rpc(port, 1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } }));
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(init["result"]["capabilities"]["tools"].is_object());

        // Notifications are accepted without a body.
        let status = ureq::post(&format!("http://127.0.0.1:{port}/mcp"))
            .send_json(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .expect("notification")
            .status();
        assert_eq!(status, 202);

        let names: Vec<String> = rpc(port, 2, "tools/list", json!({}))["result"]["tools"]
            .as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        for expected in ["ask", "search_library", "add_note", "mesh_status"] {
            assert!(names.iter().any(|n| n == expected), "missing {expected} in {names:?}");
        }

        call(port, 3, "add_note", json!({ "title": "Freezer", "body": "The freezer must stay below -18 °C." }));
        let found = call(port, 4, "search_library", json!({ "query": "freezer temperature" }));
        assert!(found["content"][0]["text"].as_str().unwrap().contains("-18"));

        let answer = call(port, 5, "ask", json!({ "prompt": "How cold should the freezer be?" }));
        assert_eq!(answer["structuredContent"]["text"], "Keep it below -18 °C.");

        let unknown = rpc(port, 6, "tools/call", json!({ "name": "nope", "arguments": {} }));
        assert_eq!(unknown["error"]["code"], -32602);
        let missing = rpc(port, 7, "tools/call", json!({ "name": "ask", "arguments": {} }));
        assert_eq!(missing["result"]["isError"], true);
    })
    .await
    .unwrap();
}

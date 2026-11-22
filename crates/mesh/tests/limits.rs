//! A manual's limit becomes a watch, and the alert it raises quotes the manual.

use aetherion_mesh::{
    limits,
    node::NodeConfig,
    protocol::{GenerateResponse, Locality, ProviderInfo},
    watch::{Source, Watch},
    CallbackProvider, Node, Provider,
};
use serde_json::json;
use std::sync::Arc;

const MANUAL: &str = "Frozen food storage\n• Keep the freezer compartment at 0°F\nor lower. \
    A restocking fee that is 35% of the purchase price applies.";

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_limit_becomes_a_watch_whose_alert_quotes_the_manual() {
    let dir = std::env::temp_dir().join(format!("amp-test-{}-limits", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = NodeConfig::new(dir, "desk");
    cfg.discovery = false;
    cfg.port = 0;
    cfg.refresh_every = std::time::Duration::from_secs(600);
    let model: Arc<dyn Provider> = Arc::new(CallbackProvider::new(
        "ollama",
        || ProviderInfo {
            id: "ollama".into(), kind: "ollama".into(), label: "ollama".into(), models: vec!["m".into()],
            locality: Locality::OnDevice, tier: 2, ready: true, detail: "test".into(),
            max_context_tokens: None, constraints: vec![], features: vec!["structured".into()],
        },
        |req| {
            let text = if req.system.as_deref() == Some(limits::SYSTEM) {
                // Right number, wrong side, plus the fee the prompt says to skip.
                json!({ "limits": [
                    { "excerpt": 1, "subject": "Freezer compartment", "kind": "temperature", "min": null, "max": 0, "unit": "F" },
                    { "excerpt": 1, "subject": "Freezer", "kind": "temperature", "min": -20, "max": 0, "unit": "F" }
                ]})
                .to_string()
            } else {
                json!({ "status": "alert", "confidence": 0.9, "reason": "Far too warm for a freezer." }).to_string()
            };
            Ok(GenerateResponse { text, provider_id: "ollama".into(), model: "m".into(), latency_ms: 1 })
        },
    ));
    let node = Node::start(cfg, vec![model]).await.expect("start node");

    let source = node.knowledge().put("Freezer manual", "file", "freezer.pdf", MANUAL, "desk").unwrap();
    let found = node.suggest_limits(&source.id).await.expect("limits");
    assert_eq!(found.len(), 1, "the invented -20 must be dropped: {found:?}");
    let limit = &found[0];
    assert_eq!((limit.min, limit.max), (None, Some(-17.8)));
    assert_eq!(limit.basis.quote, "Keep the freezer compartment at 0°F or lower.");

    // A person confirms it as a watch fed by a sensor.
    let watch = node
        .watches()
        .put(
            Watch {
                name: limit.subject.clone(),
                kind: limit.kind.clone(),
                min: limit.min,
                max: limit.max,
                sustain_minutes: 0,
                workflow: None,
                source: Source::Push,
                basis: Some(limit.basis.clone()),
                ..Watch::default()
            },
            1,
        )
        .unwrap();

    node.watch_value(&watch.id, -12.0, 1.0, "sensor").await.expect("reading");
    let alert = node.watches().alerts().into_iter().find(|a| a.watch_id == watch.id).expect("an alert");
    assert_eq!(alert.basis.as_ref().map(|b| b.source_title.as_str()), Some("Freezer manual"));
    assert!(alert.detail.contains("Freezer manual says: “Keep the freezer compartment at 0°F or lower.”"), "{}", alert.detail);
}
